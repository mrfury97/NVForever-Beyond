//! NVForever Live Engine Studio — native in-engine interactive IPC server (Phases L1–L3).
//!
//! Strictly opt-in: activated only when `--live-studio <ready_json_path>` (or env
//! `NVF_LIVE_STUDIO_READY`) is provided. When inactive, no thread, socket, render pipeline,
//! or ECS system runs (zero runtime cost in normal play and release builds).
//!
//! Architecture & invariants:
//! - Loopback-only (`127.0.0.1:0`) NDJSON TCP listener with a per-session 128-bit UUID token
//!   written atomically to `<ready_json_path>` once bound.
//! - Background listener/connection thread NEVER touches Bevy, wgpu, or game state. Every
//!   command is queued into a mutex-protected `VecDeque` and executed strictly on Bevy's main
//!   `Update` schedule via [`tick_live_studio`].
//! - Multi-frame operations (`step`, `shot`, `profile`, `inspect_pixel`, `console`, `ui`,
//!   `teleport`) advance cleanly across frames without blocking the render loop.

use crate::deep_probe::{DeepProbeState, ProbeAction};
use crate::fly::{FlyCam, WorldCamera};
use crate::graphics::Graphics;
use crate::outer_world_gpu::OuterWorldGpuState;
use crate::shader_overlay::{
    self, EnvironmentControl, GfxBoolKey, ShaderOverlayState, StudioUiAction, StudioUiBridge,
};
use crate::sky::SkyState;
use crate::surface_buffer::{self, SurfaceBufferLiveConsumers};
use crate::world::{bevy_to_game, game_to_bevy, WorldData};
use bevy::camera::MainPassResolutionOverride;
use bevy::camera::primitives::Aabb;
use bevy::core_pipeline::core_3d::NvfSurfaceBuffer;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::gpu_readback::{ReadbackComplete, ReadbackOnce};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{storage_buffer_sized, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor,
    BufferUsages, CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor,
    PipelineCache, ShaderStages, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::{Shader, Source};
use fnv_world::land::{load_land, LandParts, SIDE};
use nvf_play::console::Console;
use nvf_play::loading::TravelRequest;
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::sim::SimState;
use nvf_play::window_shot::{rgb8, HdrScale};
use nvf_play::{DrawOnly, PlayWorld, RefVisual};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const READY_ENV: &str = "NVF_LIVE_STUDIO_READY";
pub(crate) const SHADER_DIR_ENV: &str = "NVF_LIVE_STUDIO_SHADER_DIR";
const INSPECT_WORDS: usize = 20;
const INSPECT_BYTES: usize = INSPECT_WORDS * 4;
const PROTOCOL_VERSION: u32 = 1;

static STUDIO_PIPELINES_READY: AtomicU64 = AtomicU64::new(0);
static STUDIO_PIPELINES_WAITING: AtomicU64 = AtomicU64::new(0);

fn studio_pipelines_waiting() -> u64 {
    STUDIO_PIPELINES_WAITING.load(Ordering::Relaxed)
}

fn studio_pipelines_ready() -> u64 {
    STUDIO_PIPELINES_READY.load(Ordering::Relaxed)
}

fn track_studio_pipelines(cache: Res<PipelineCache>) {
    STUDIO_PIPELINES_READY.store(cache.pipelines().count() as u64, Ordering::Relaxed);
    STUDIO_PIPELINES_WAITING.store(cache.waiting_pipelines().count() as u64, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// Plugin & Startup Config
// ---------------------------------------------------------------------------

#[derive(Resource, Clone)]
pub(crate) struct LiveStudioConfig {
    pub shader_src_dir: Option<PathBuf>,
}

pub(crate) struct LiveStudioPlugin;

impl Plugin for LiveStudioPlugin {
    fn build(&self, app: &mut App) {
        let ready_path = app
            .world()
            .get_resource::<crate::Args>()
            .and_then(|a| a.live_studio.clone())
            .or_else(|| std::env::var_os(READY_ENV).filter(|v| !v.is_empty()).map(PathBuf::from));
        let Some(ready_path) = ready_path else {
            // Strictly inert when --live-studio / NVF_LIVE_STUDIO_READY is absent.
            return;
        };
        let shader_src_dir = app
            .world()
            .get_resource::<crate::Args>()
            .and_then(|a| a.live_studio_shader_dir.clone())
            .or_else(|| std::env::var_os(SHADER_DIR_ENV).filter(|v| !v.is_empty()).map(PathBuf::from))
            .or_else(detect_default_shader_root);

        let queue: Arc<Mutex<VecDeque<IncomingRequest>>> = Arc::new(Mutex::new(VecDeque::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let token = uuid::Uuid::new_v4().to_string();

        match start_tcp_server(&ready_path, &token, Arc::clone(&queue), Arc::clone(&shutdown)) {
            Ok(port) => {
                info!(
                    "live studio: listening on 127.0.0.1:{port} (ready: {})",
                    ready_path.display()
                );
            }
            Err(e) => {
                error!("live studio: failed to start IPC server: {e}");
                return;
            }
        }

        // Enable Vulkan GPU timestamp queries while Live Studio is active so `studio_profile`
        // reports real GPU pass timings in both `--explore` and `--play` modes (zero cost when
        // `--live-studio` is absent, since `build` returns early above).
        crate::graphics::ensure_render_diagnostics(app);

        app.insert_resource(LiveStudioConfig { shader_src_dir })
            .insert_resource(LiveStudioRuntime {
                queue,
                shutdown,
                frame_count: 0,
                next_inspect_seq: 1,
                active: None,
                last_fps: 0.0,
                last_frame_ms: 0.0,
            })
            .init_resource::<PixelInspectRequest>()
            .init_resource::<PixelInspectResult>()
            .add_plugins(ExtractResourcePlugin::<PixelInspectRequest>::default())
            .add_plugins(ExtractResourcePlugin::<PixelInspectBuffer>::default())
            .add_systems(Startup, init_inspect_buffer)
            .add_systems(Update, tick_live_studio);

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .add_systems(RenderStartup, init_inspect_pipeline)
                .add_systems(Render, track_studio_pipelines.in_set(RenderSystems::Render))
                .add_systems(
                    Core3d,
                    run_inspect_pixel
                        .in_set(Core3dSystems::MainPass)
                        .after(crate::surface_buffer::resolve::first_sample_resolve)
                        .before(bevy::pbr::main_transmissive_pass_3d),
                );
        }
    }
}

fn detect_default_shader_root() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors() {
            if anc.join("nvforever").join("src").is_dir() && anc.join("nvf-assets").join("src").is_dir() {
                return Some(anc.to_path_buf());
            }
            let eng = anc.join("engine");
            if eng.join("nvforever").join("src").is_dir() && eng.join("nvf-assets").join("src").is_dir() {
                return Some(eng);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            let eng = anc.join("engine");
            if eng.join("nvforever").join("src").is_dir() && eng.join("nvf-assets").join("src").is_dir() {
                return Some(eng);
            }
            if anc.join("nvforever").join("src").is_dir() && anc.join("nvf-assets").join("src").is_dir() {
                return Some(anc.to_path_buf());
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Loopback NDJSON TCP Server
// ---------------------------------------------------------------------------

struct IncomingRequest {
    cmd: String,
    params: Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

fn start_tcp_server(
    ready_path: &Path,
    token: &str,
    queue: Arc<Mutex<VecDeque<IncomingRequest>>>,
    shutdown: Arc<AtomicBool>,
) -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("bind 127.0.0.1:0 failed: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {e}"))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking failed: {e}"))?;

    // Write ready file atomically (write temp + rename) so the supervisor never sees partial JSON.
    if let Some(parent) = ready_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create_dir_all {} failed: {e}", parent.display()))?;
        }
    }
    let ready_payload = json!({
        "protocol": PROTOCOL_VERSION,
        "host": "127.0.0.1",
        "port": port,
        "pid": std::process::id(),
        "token": token,
    });
    let tmp_path = ready_path.with_extension("json.tmp");
    std::fs::write(&tmp_path, serde_json::to_vec_pretty(&ready_payload).unwrap_or_default())
        .map_err(|e| format!("write {} failed: {e}", tmp_path.display()))?;
    let _ = std::fs::remove_file(ready_path);
    std::fs::rename(&tmp_path, ready_path)
        .map_err(|e| format!("rename ready file {} failed: {e}", ready_path.display()))?;

    let token_owned = token.to_string();
    std::thread::Builder::new()
        .name("nvf-live-studio-ipc".into())
        .spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let q = Arc::clone(&queue);
                        let tok = token_owned.clone();
                        let sd = Arc::clone(&shutdown);
                        let _ = std::thread::Builder::new()
                            .name("nvf-live-studio-conn".into())
                            .spawn(move || handle_connection(stream, &tok, q, sd));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
            }
        })
        .map_err(|e| format!("spawn ipc thread failed: {e}"))?;

    Ok(port)
}

fn handle_connection(
    stream: TcpStream,
    expected_token: &str,
    queue: Arc<Mutex<VecDeque<IncomingRequest>>>,
    shutdown: Arc<AtomicBool>,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut authed = false;

    while !shutdown.load(Ordering::Relaxed) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let resp = process_wire_line(trimmed, expected_token, &mut authed, &queue);
                let mut encoded = serde_json::to_string(&resp).unwrap_or_else(|_| {
                    r#"{"id":0,"ok":false,"error":"failed to encode response"}"#.to_string()
                });
                encoded.push('\n');
                if writer.write_all(encoded.as_bytes()).is_err() || writer.flush().is_err() {
                    break;
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
}

fn process_wire_line(
    trimmed: &str,
    expected_token: &str,
    authed: &mut bool,
    queue: &Arc<Mutex<VecDeque<IncomingRequest>>>,
) -> Value {
    let parsed: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => return json!({ "id": 0, "ok": false, "error": format!("invalid json: {e}") }),
    };
    let id = parsed.get("id").and_then(Value::as_u64).unwrap_or(0);
    if !*authed {
        let supplied = parsed.get("token").and_then(Value::as_str).unwrap_or("");
        if supplied != expected_token {
            return json!({ "id": id, "ok": false, "error": "unauthorized: invalid or missing session token" });
        }
        *authed = true;
    }
    let Some(cmd) = parsed.get("cmd").and_then(Value::as_str) else {
        return json!({ "id": id, "ok": false, "error": "missing `cmd` string" });
    };
    let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
    if cmd == "ping" {
        return json!({ "id": id, "ok": true, "data": { "pong": true, "protocol": PROTOCOL_VERSION } });
    }
    let timeout_s = params
        .get("timeout_s")
        .and_then(Value::as_f64)
        .unwrap_or(60.0)
        .clamp(1.0, 300.0);

    let (tx, rx) = mpsc::sync_channel::<Result<Value, String>>(1);
    {
        let Ok(mut guard) = queue.lock() else {
            return json!({ "id": id, "ok": false, "error": "internal queue lock poisoned" });
        };
        guard.push_back(IncomingRequest {
            cmd: cmd.to_string(),
            params,
            reply_tx: tx,
        });
    }
    match rx.recv_timeout(Duration::from_secs_f64(timeout_s)) {
        Ok(Ok(data)) => json!({ "id": id, "ok": true, "data": data }),
        Ok(Err(err)) => json!({ "id": id, "ok": false, "error": err }),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            json!({ "id": id, "ok": false, "error": format!("command `{cmd}` timed out after {timeout_s:.1}s") })
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            json!({ "id": id, "ok": false, "error": "engine main loop disconnected" })
        }
    }
}

// ---------------------------------------------------------------------------
// Main-Thread Command State Machine
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct LiveStudioRuntime {
    queue: Arc<Mutex<VecDeque<IncomingRequest>>>,
    shutdown: Arc<AtomicBool>,
    frame_count: u64,
    next_inspect_seq: u32,
    active: Option<ActiveOp>,
    last_fps: f32,
    last_frame_ms: f32,
}

impl Drop for LiveStudioRuntime {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

enum ActiveOp {
    WaitFrames {
        remaining: u32,
        payload: Value,
        reply_tx: mpsc::SyncSender<Result<Value, String>>,
    },
    Shot(ShotOp),
    Profile(ProfileOp),
    Console(ConsoleOp),
    Ui(UiOp),
    InspectPixel(InspectPixelOp),
}

type ShotSlot = Arc<Mutex<Option<Result<(PathBuf, u32, u32), String>>>>;

struct ShotOp {
    out_dir: PathBuf,
    slug: String,
    targets: Vec<(String, usize)>,
    index: usize,
    settle_frames: u32,
    wait_remaining: u32,
    saved_debug_idx: usize,
    saved_env_override: bool,
    in_flight: Option<ShotSlot>,
    captured: Map<String, Value>,
    dims: Option<(u32, u32)>,
    deadline: Instant,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

struct ProfileOp {
    started: bool,
    target_frames: Option<u64>,
    start_frame: u64,
    deadline: Instant,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

struct ConsoleOp {
    start_line_count: usize,
    wait_after_done: u32,
    deadline: Instant,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

struct UiOp {
    wait_frames: u32,
    deadline: Instant,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

struct InspectPixelOp {
    px: u32,
    py: u32,
    seq: u32,
    ray_hit: Option<Value>,
    phase: InspectPhase,
    prev_studio_inspect: bool,
    deadline: Instant,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
}

enum InspectPhase {
    Warmup(u32),
    WaitingReadback,
}

fn tick_live_studio(world: &mut World) {
    let dt = world
        .get_resource::<Time<Real>>()
        .map_or(0.0, |t| t.delta_secs());
    let (frame_count, had_active) = {
        let Some(mut rt) = world.get_resource_mut::<LiveStudioRuntime>() else {
            return;
        };
        rt.frame_count = rt.frame_count.saturating_add(1);
        if dt > 0.0 {
            rt.last_frame_ms = dt * 1000.0;
            rt.last_fps = 1.0 / dt;
        }
        (rt.frame_count, rt.active.is_some())
    };

    if had_active {
        let active = world
            .resource_mut::<LiveStudioRuntime>()
            .active
            .take();
        if let Some(op) = active {
            let next = advance_active_op(world, op, frame_count);
            world.resource_mut::<LiveStudioRuntime>().active = next;
        }
        return;
    }

    // Pop one request per tick when idle.
    let next_req = {
        let rt = world.resource::<LiveStudioRuntime>();
        let mut guard = match rt.queue.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        guard.pop_front()
    };

    let Some(req) = next_req else {
        return;
    };

    if let Some(op) = dispatch_command(world, &req.cmd, &req.params, req.reply_tx, frame_count) {
        world.resource_mut::<LiveStudioRuntime>().active = Some(op);
    }
}

fn advance_active_op(world: &mut World, op: ActiveOp, frame_count: u64) -> Option<ActiveOp> {
    match op {
        ActiveOp::WaitFrames { mut remaining, mut payload, reply_tx } => {
            if remaining > 0 {
                remaining -= 1;
                return Some(ActiveOp::WaitFrames { remaining, payload, reply_tx });
            }
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("frame".to_string(), json!(frame_count));
            }
            let _ = reply_tx.send(Ok(payload));
            None
        }
        ActiveOp::Shot(mut shot) => {
            if Instant::now() >= shot.deadline {
                if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
                    shader_overlay::apply_debug_view_index(&mut ov.config, shot.saved_debug_idx);
                    ov.env_bend_debug_override = shot.saved_env_override;
                }
                let _ = shot.reply_tx.send(Err(
                    "screenshot capture timed out (window minimized, closed, or duplicate capture on same frame)".to_string(),
                ));
                return None;
            }
            // Check if an async PNG write is in flight.
            if let Some(slot) = shot.in_flight.clone() {
                let done = slot.lock().ok().and_then(|mut g| g.take());
                match done {
                    None => return Some(ActiveOp::Shot(shot)),
                    Some(Ok((path, w, h))) => {
                        let (target_name, _) = &shot.targets[shot.index];
                        shot.captured
                            .insert(target_name.clone(), Value::String(path.display().to_string()));
                        shot.dims = Some((w, h));
                        shot.in_flight = None;
                        shot.index += 1;
                        if shot.index >= shot.targets.len() {
                            // Restore previous debug view cleanly.
                            if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
                                shader_overlay::apply_debug_view_index(&mut ov.config, shot.saved_debug_idx);
                                ov.env_bend_debug_override = shot.saved_env_override;
                            }
                            let dims = shot.dims.unwrap_or((0, 0));
                            let _ = shot.reply_tx.send(Ok(json!({
                                "slug": shot.slug,
                                "out_dir": shot.out_dir.display().to_string(),
                                "width": dims.0,
                                "height": dims.1,
                                "paths": Value::Object(shot.captured),
                                "frame": frame_count,
                            })));
                            return None;
                        }
                        // Switch to the next target's debug view and settle.
                        let (_, next_idx) = shot.targets[shot.index];
                        if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
                            shader_overlay::apply_debug_view_index(&mut ov.config, next_idx);
                            ov.env_bend_debug_override = false;
                        }
                        let needs_gbuf_alloc = next_idx >= 17 && surface_buffer::live_vram_snapshot().0 == 0;
                        shot.wait_remaining = if needs_gbuf_alloc {
                            shot.settle_frames.max(4)
                        } else {
                            shot.settle_frames.max(1)
                        };
                        shot.deadline = Instant::now() + Duration::from_secs(45);
                        return Some(ActiveOp::Shot(shot));
                    }
                    Some(Err(err)) => {
                        if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
                            shader_overlay::apply_debug_view_index(&mut ov.config, shot.saved_debug_idx);
                            ov.env_bend_debug_override = shot.saved_env_override;
                        }
                        let _ = shot.reply_tx.send(Err(err));
                        return None;
                    }
                }
            }

            // Hold capture while newly-triggered shader/G-buffer pipelines are still compiling
            // (so first-time G-buffer debug views never capture an uncompiled blank frame).
            if studio_pipelines_waiting() > 0 {
                shot.wait_remaining = shot.wait_remaining.max(2);
                return Some(ActiveOp::Shot(shot));
            }
            if shot.wait_remaining > 0 {
                shot.wait_remaining -= 1;
                return Some(ActiveOp::Shot(shot));
            }

            // Spawn screenshot capture for current target.
            let (target_name, _) = shot.targets[shot.index].clone();
            let file_name = if shot.targets.len() == 1 && target_name == "final" {
                format!("{}.png", shot.slug)
            } else {
                format!("{}_{}.png", shot.slug, sanitize_slug(&target_name))
            };
            let out_path = shot.out_dir.join(file_name);
            let slot: ShotSlot =
                Arc::new(Mutex::new(None));
            let slot_clone = Arc::clone(&slot);
            let path_clone = out_path.clone();
            world
                .spawn(Screenshot::primary_window())
                .observe(move |ev: On<ScreenshotCaptured>| {
                    let img = &ev.image;
                    let (w, h, fmt, hdr) = (
                        img.width(),
                        img.height(),
                        img.texture_descriptor.format,
                        HdrScale::now(),
                    );
                    let data = img.data.clone().unwrap_or_default();
                    let slot_bg = Arc::clone(&slot_clone);
                    let p = path_clone.clone();
                    std::thread::spawn(move || {
                        let res = rgb8(&data, w, h, fmt, hdr)
                            .and_then(|rgb| nvf_play::photo_mode::write_png(&p, w, h, &rgb))
                            .map(|()| (p, w, h));
                        if let Ok(mut g) = slot_bg.lock() {
                            *g = Some(res);
                        }
                    });
                });
            shot.in_flight = Some(slot);
            Some(ActiveOp::Shot(shot))
        }
        ActiveOp::Profile(mut prof) => {
            if Instant::now() >= prof.deadline {
                if let Some(mut dp) = world.get_resource_mut::<DeepProbeState>() {
                    if dp.is_capturing() {
                        dp.pending_actions.push(ProbeAction::StopCapture);
                    }
                }
                let _ = prof.reply_tx.send(Err("DeepProbe capture timed out".to_string()));
                return None;
            }
            if let Some(target_f) = prof.target_frames {
                if prof.started && frame_count.saturating_sub(prof.start_frame) >= target_f {
                    if let Some(mut dp) = world.get_resource_mut::<DeepProbeState>() {
                        if dp.is_capturing() {
                            dp.pending_actions.push(ProbeAction::StopCapture);
                        }
                    }
                    prof.target_frames = None;
                }
            }
            let capturing = world
                .get_resource::<DeepProbeState>()
                .is_some_and(|dp| dp.is_capturing() || !dp.pending_actions.is_empty());
            if !prof.started {
                if capturing {
                    prof.started = true;
                }
                return Some(ActiveOp::Profile(prof));
            }
            if capturing {
                return Some(ActiveOp::Profile(prof));
            }
            crate::deep_probe::writer::flush(Duration::from_secs(3));
            let summary_json = world
                .get_resource::<DeepProbeState>()
                .map(|dp| serialize_probe_summary(&dp.summary))
                .unwrap_or_else(|| json!({ "valid": false }));
            let _ = prof.reply_tx.send(Ok(summary_json));
            None
        }
        ActiveOp::Console(mut cop) => {
            let busy = world
                .get_resource::<Console>()
                .is_some_and(|c| c.has_programmatic());
            if busy && Instant::now() < cop.deadline {
                return Some(ActiveOp::Console(cop));
            }
            if cop.wait_after_done > 0 {
                cop.wait_after_done -= 1;
                return Some(ActiveOp::Console(cop));
            }
            let output: Vec<String> = world
                .get_resource::<Console>()
                .map(|c| {
                    let all = c.lines();
                    let start = cop.start_line_count.min(all.len());
                    all[start..].to_vec()
                })
                .unwrap_or_default();
            let _ = cop.reply_tx.send(Ok(json!({
                "output": output,
                "frame": frame_count,
            })));
            None
        }
        ActiveOp::Ui(uop) => {
            if Instant::now() >= uop.deadline {
                if let Some(mut b) = world.get_resource_mut::<StudioUiBridge>() {
                    b.request = None;
                    b.response = None;
                }
                let _ = uop.reply_tx.send(Err("studio_ui timed out waiting for overlay system".to_string()));
                return None;
            }
            let resp = world
                .get_resource_mut::<StudioUiBridge>()
                .and_then(|mut b| b.response.take());
            if let Some(res) = resp {
                return match res {
                    Ok(payload) if uop.wait_frames > 0 => Some(ActiveOp::WaitFrames {
                        remaining: uop.wait_frames,
                        payload,
                        reply_tx: uop.reply_tx,
                    }),
                    reply => {
                        let _ = uop.reply_tx.send(reply);
                        None
                    }
                };
            }
            Some(ActiveOp::Ui(uop))
        }
        ActiveOp::InspectPixel(mut iop) => {
            if Instant::now() >= iop.deadline {
                restore_studio_inspect(world, iop.prev_studio_inspect);
                clear_inspect_request(world);
                let _ = iop.reply_tx.send(Err("inspect_pixel readback timed out".to_string()));
                return None;
            }
            match iop.phase {
                InspectPhase::Warmup(rem) => {
                    if studio_pipelines_waiting() > 0 {
                        iop.phase = InspectPhase::Warmup(rem.max(2));
                        return Some(ActiveOp::InspectPixel(iop));
                    }
                    if rem > 0 {
                        iop.phase = InspectPhase::Warmup(rem - 1);
                        return Some(ActiveOp::InspectPixel(iop));
                    }
                    // Arm 1-pixel compute sampler with unique sequence tag and spawn async GPU readback.
                    let expected_seq = iop.seq;
                    if let Some(mut req) = world.get_resource_mut::<PixelInspectRequest>() {
                        req.active = true;
                        req.px = iop.px;
                        req.py = iop.py;
                        req.seq = expected_seq;
                    }
                    if let Some(mut res) = world.get_resource_mut::<PixelInspectResult>() {
                        res.words = None;
                        res.seq = 0;
                    }
                    if let Some(buf_handle) =
                        world.get_resource::<PixelInspectBuffer>().map(|b| b.0.clone())
                    {
                        world
                            .spawn((Name::new("Live studio pixel readback"), ReadbackOnce::buffer(buf_handle)))
                            .observe(move |ev: On<ReadbackComplete>, mut res: ResMut<PixelInspectResult>, mut commands: Commands| {
                                if ev.data.len() >= INSPECT_BYTES {
                                    let mut words = [0u32; INSPECT_WORDS];
                                    for (i, chunk) in ev.data[..INSPECT_BYTES].as_chunks::<4>().0.iter().enumerate() {
                                        words[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                                    }
                                    res.seq = expected_seq;
                                    res.words = Some(words);
                                }
                                commands.entity(ev.entity).despawn();
                            });
                        iop.phase = InspectPhase::WaitingReadback;
                        Some(ActiveOp::InspectPixel(iop))
                    } else {
                        restore_studio_inspect(world, iop.prev_studio_inspect);
                        let _ = iop.reply_tx.send(Ok(json!({
                            "x": iop.px,
                            "y": iop.py,
                            "gbuffer": null,
                            "ray_hit": iop.ray_hit,
                            "note": "G-buffer inspect buffer not initialized",
                        })));
                        None
                    }
                }
                InspectPhase::WaitingReadback => {
                    let matched = world.get_resource_mut::<PixelInspectResult>().and_then(|mut r| {
                        if r.seq == iop.seq {
                            r.words.take()
                        } else {
                            None
                        }
                    });
                    let Some(words) = matched else {
                        return Some(ActiveOp::InspectPixel(iop));
                    };
                    restore_studio_inspect(world, iop.prev_studio_inspect);
                    clear_inspect_request(world);
                    // Verify GPU dispatch actually ran for this sequence tag (words[16] == iop.seq).
                    if words[16] != iop.seq || words[12] == 0 || words[13] == 0 {
                        let _ = iop.reply_tx.send(Ok(json!({
                            "x": iop.px,
                            "y": iop.py,
                            "gbuffer": null,
                            "ray_hit": iop.ray_hit,
                            "note": "G-buffer was not attached or pipeline still compiling on this view",
                            "frame": frame_count,
                        })));
                        return None;
                    }
                    let gbuf = decode_gbuffer_words(&words);
                    let _ = iop.reply_tx.send(Ok(json!({
                        "x": iop.px,
                        "y": iop.py,
                        "gbuffer": gbuf,
                        "ray_hit": iop.ray_hit,
                        "frame": frame_count,
                    })));
                    None
                }
            }
        }
    }
}

fn restore_studio_inspect(world: &mut World, prev: bool) {
    if let Some(mut live) = world.get_resource_mut::<SurfaceBufferLiveConsumers>() {
        live.studio_inspect = prev;
    }
}

fn clear_inspect_request(world: &mut World) {
    if let Some(mut req) = world.get_resource_mut::<PixelInspectRequest>() {
        req.active = false;
    }
}

// ---------------------------------------------------------------------------
// Command Dispatch
// ---------------------------------------------------------------------------

fn dispatch_command(
    world: &mut World,
    cmd: &str,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
    frame_count: u64,
) -> Option<ActiveOp> {
    match cmd {
        "status" => {
            let st = collect_status(world, frame_count);
            let _ = reply_tx.send(Ok(st));
            None
        }
        "step" => {
            let frames = params.get("frames").and_then(Value::as_u64).unwrap_or(1).clamp(1, 600) as u32;
            Some(ActiveOp::WaitFrames {
                remaining: frames.saturating_sub(1),
                payload: json!({ "stepped": frames }),
                reply_tx,
            })
        }
        "move" | "teleport" => handle_move(world, params, reply_tx),
        "sky" => handle_sky(world, params, reply_tx),
        "shot" => handle_shot(world, params, reply_tx),
        "shader_get" => {
            let res = handle_shader_get(world);
            let _ = reply_tx.send(res);
            None
        }
        "shader_set" => handle_shader_set(world, params, reply_tx),
        "shader_reload_config" => handle_shader_reload_config(world, reply_tx),
        "reload_shaders" => handle_reload_shaders(world, params, reply_tx),
        "profile" => handle_profile(world, params, reply_tx, frame_count),
        "console" => handle_console(world, params, reply_tx),
        "query_scene" => {
            let res = handle_query_scene(world, params);
            let _ = reply_tx.send(res);
            None
        }
        "frame_object" => handle_frame_object(world, params, reply_tx),
        "inspect_pixel" => handle_inspect_pixel(world, params, reply_tx),
        "ui" => handle_ui(world, params, reply_tx),
        "quit" => {
            world.write_message(AppExit::Success);
            let _ = reply_tx.send(Ok(json!({ "quitting": true })));
            None
        }
        other => {
            let _ = reply_tx.send(Err(format!("unknown live studio command `{other}`")));
            None
        }
    }
}

// ---------------------------------------------------------------------------
// L1 Handlers: status, move/teleport, sky, shot, shader_*, profile, console
// ---------------------------------------------------------------------------

fn read_camera_pose(world: &mut World) -> Option<(Vec3, Vec3, f32, f32)> {
    let mut q = world.query_filtered::<(&Transform, &FlyCam), WorldCamera>();
    let (tf, fly) = q.iter(world).next()?;
    let bevy_pos = tf.translation;
    let game_pos = bevy_to_game(bevy_pos);
    let heading_deg = if let Some(p) = world.get_resource::<Player>() {
        p.heading.to_degrees().rem_euclid(360.0)
    } else {
        (-fly.yaw).to_degrees().rem_euclid(360.0)
    };
    let pitch_deg = if let Some(p) = world.get_resource::<Player>() {
        p.pitch.to_degrees()
    } else {
        fly.pitch.to_degrees()
    };
    Some((game_pos, bevy_pos, heading_deg, pitch_deg))
}

fn collect_status(world: &mut World, frame_count: u64) -> Value {
    let play_mode = world.contains_resource::<Player>();
    let pose = read_camera_pose(world);
    let (game_pos, bevy_pos, heading_deg, pitch_deg) = pose.unwrap_or((Vec3::ZERO, Vec3::ZERO, 0.0, 0.0));
    let (hour, weather_edid, weather_id, is_interior) = world
        .get_resource::<SkyState>()
        .map(|s| {
            (
                s.hour,
                s.weather.edid.clone().unwrap_or_default(),
                format!("0x{:08X}", s.weather.form_id),
                s.interior.is_some(),
            )
        })
        .unwrap_or((12.0, String::new(), String::new(), false));
    let (cell_name, world_id) = {
        let loc = world.get_resource::<nvf_play::Location>();
        let wd = world.get_resource::<WorldData>();
        if let Some(l) = loc {
            let name = l
                .interior
                .and_then(|id| wd.and_then(|w| record_sub_zstr(w, id, b"EDID")))
                .unwrap_or_else(|| format!("grid({},{})", (game_pos.x / fnv_world::CELL_SIZE).floor() as i32, (game_pos.y / fnv_world::CELL_SIZE).floor() as i32));
            (name, format!("0x{:08X}", l.world))
        } else if let Some(w) = wd {
            let gx = (game_pos.x / fnv_world::CELL_SIZE).floor() as i32;
            let gy = (game_pos.y / fnv_world::CELL_SIZE).floor() as i32;
            let name = w
                .grid_cell((gx, gy))
                .and_then(|c| c.edid.clone())
                .unwrap_or_else(|| format!("{gx},{gy}"));
            (name, format!("0x{:08X}", w.world))
        } else {
            (String::new(), String::new())
        }
    };
    let (vram_bytes, vram_w, vram_h, vram_samples) = surface_buffer::live_vram_snapshot();
    let live_consumers = world
        .get_resource::<SurfaceBufferLiveConsumers>()
        .copied()
        .unwrap_or_default();
    let (ov_open, ov_page, dbg_idx, dbg_name, ov_dirty, ov_fps, ov_ms) = world
        .get_resource::<ShaderOverlayState>()
        .map(|ov| {
            let idx = shader_overlay::debug_view_index(&ov.config);
            (
                ov.open,
                ov.active_page.label().to_string(),
                idx,
                shader_overlay::debug_view_name(idx),
                ov.dirty(),
                ov.fps,
                ov.frame_ms,
            )
        })
        .unwrap_or((false, String::new(), 0, String::new(), false, 0.0, 0.0));
    let rt_fps = world.get_resource::<LiveStudioRuntime>().map_or(0.0, |r| r.last_fps);
    let rt_ms = world.get_resource::<LiveStudioRuntime>().map_or(0.0, |r| r.last_frame_ms);
    let gfx = world
        .get_resource::<Graphics>()
        .map(|g| Value::Object(GfxBoolKey::all_map(g)))
        .unwrap_or(Value::Null);

    json!({
        "protocol": PROTOCOL_VERSION,
        "pid": std::process::id(),
        "mode": if play_mode { "play" } else { "explore" },
        "frame": frame_count,
        "fps": if ov_fps > 0.0 { ov_fps } else { rt_fps },
        "frame_ms": if ov_ms > 0.0 { ov_ms } else { rt_ms },
        "pipelines_ready": studio_pipelines_ready(),
        "pipelines_waiting": studio_pipelines_waiting(),
        "world": world_id,
        "cell": cell_name,
        "interior": is_interior,
        "pos": [game_pos.x, game_pos.y, game_pos.z],
        "bevy_pos": [bevy_pos.x, bevy_pos.y, bevy_pos.z],
        "heading_deg": heading_deg,
        "pitch_deg": pitch_deg,
        "hour": hour,
        "weather": weather_edid,
        "weather_id": weather_id,
        "overlay": {
            "open": ov_open,
            "page": ov_page,
            "debug_view_index": dbg_idx,
            "debug_view_name": dbg_name,
            "dirty": ov_dirty,
        },
        "gbuffer": {
            "vram_bytes": vram_bytes,
            "vram_mb": (vram_bytes as f64) / 1e6,
            "width": vram_w,
            "height": vram_h,
            "samples": vram_samples,
            "ssgi": live_consumers.ssgi,
            "ssr_universal": live_consumers.ssr_universal,
            "wetness": live_consumers.wetness,
            "sss": live_consumers.sss,
            "flashlight": live_consumers.flashlight,
            "debug_view": live_consumers.debug_view.map(|c| format!("{c:?}")),
        },
        "graphics": gfx,
    })
}

fn handle_move(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(2).min(300) as u32;
    let heading_opt = params.get("heading").or_else(|| params.get("heading_deg")).and_then(Value::as_f64).map(|v| v as f32);
    let pitch_opt = params.get("pitch").or_else(|| params.get("pitch_deg")).and_then(Value::as_f64).map(|v| v as f32);
    let cell_opt = params.get("cell").or_else(|| params.get("coc")).and_then(Value::as_str);

    let pos_opt: Option<Vec3> = if let Some(arr) = params.get("pos").and_then(Value::as_array) {
        if arr.len() == 3 {
            match (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64()) {
                (Some(x), Some(y), Some(z)) => Some(Vec3::new(x as f32, y as f32, z as f32)),
                _ => None,
            }
        } else {
            None
        }
    } else if let (Some(x), Some(y), Some(z)) = (
        params.get("x").and_then(Value::as_f64),
        params.get("y").and_then(Value::as_f64),
        params.get("z").and_then(Value::as_f64),
    ) {
        Some(Vec3::new(x as f32, y as f32, z as f32))
    } else {
        None
    };

    let play_mode = world.contains_resource::<Player>();
    if play_mode {
        if let Some(cell_name) = cell_opt {
            // Use nvf_play::console::coc when changing cells in --play mode.
            let coc_res = {
                let sim = world.get_resource::<SimState>();
                let pw = world.get_resource::<PlayWorld>();
                match (sim, pw) {
                    (Some(sim), Some(pw)) => nvf_play::console::coc(sim, &pw.0, cell_name),
                    _ => Err("play world/sim not available".to_string()),
                }
            };
            match coc_res {
                Ok((mut travel, label)) => {
                    if let Some(p) = pos_opt {
                        travel.feet = [p.x, p.y, p.z];
                    }
                    if let Some(h) = heading_opt {
                        travel.heading_deg = h;
                    }
                    if let Some(pi) = pitch_opt {
                        travel.pitch_deg = Some(pi);
                    }
                    world.write_message(TravelRequest(travel));
                    return Some(ActiveOp::WaitFrames {
                        remaining: wait_frames.max(4),
                        payload: json!({ "travelled": label, "mode": "play" }),
                        reply_tx,
                    });
                }
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                    return None;
                }
            }
        }
        // In-place player move in --play mode.
        let mut new_feet = None;
        if let Some(mut p) = world.get_resource_mut::<Player>() {
            if let Some(pos) = pos_opt {
                p.feet = [pos.x, pos.y, pos.z];
                new_feet = Some(p.feet);
            }
            if let Some(h) = heading_opt {
                p.heading = h.to_radians();
            }
            if let Some(pi) = pitch_opt {
                p.pitch = pi.clamp(-89.0, 89.0).to_radians();
            }
        }
        if let Some(feet) = new_feet {
            if let Some(mut phys) = world.get_resource_mut::<PhysState>() {
                phys.arrive_player(feet);
            }
        }
    } else {
        // Explore mode: resolve optional exterior cell center, then update FlyCam + Transform.
        let resolved_pos = if let Some(p) = pos_opt {
            Some(p)
        } else if let Some(cell_name) = cell_opt {
            match resolve_exterior_cell_pos(world, cell_name) {
                Ok(p) => Some(p),
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                    return None;
                }
            }
        } else {
            None
        };

        let mut q = world.query_filtered::<(&mut Transform, &mut FlyCam), WorldCamera>();
        let Some((mut tf, mut fly)) = q.iter_mut(world).next() else {
            let _ = reply_tx.send(Err("world camera not found".to_string()));
            return None;
        };
        if let Some(gp) = resolved_pos {
            tf.translation = game_to_bevy().transform_point(gp);
        }
        if let Some(h) = heading_opt {
            fly.yaw = -h.to_radians();
        }
        if let Some(pi) = pitch_opt {
            fly.pitch = pi.clamp(-89.0, 89.0).to_radians();
        }
        tf.rotation = Quat::from_euler(EulerRot::YXZ, fly.yaw, fly.pitch, 0.0);
    }

    let (gp, _, h, pi) = read_camera_pose(world).unwrap_or((Vec3::ZERO, Vec3::ZERO, 0.0, 0.0));
    Some(ActiveOp::WaitFrames {
        remaining: wait_frames,
        payload: json!({
            "pos": [gp.x, gp.y, gp.z],
            "heading_deg": h,
            "pitch_deg": pi,
        }),
        reply_tx,
    })
}

fn resolve_exterior_cell_pos(world: &World, cell_name: &str) -> Result<Vec3, String> {
    let wd = world
        .get_resource::<WorldData>()
        .ok_or_else(|| "WorldData not loaded".to_string())?;
    let grid = if let Some((a, b)) = cell_name.split_once(',') {
        match (a.trim().parse::<i32>(), b.trim().parse::<i32>()) {
            (Ok(gx), Ok(gy)) => (gx, gy),
            _ => return Err(format!("invalid cell grid `{cell_name}`")),
        }
    } else {
        wd.index
            .cell_by_name(cell_name)
            .and_then(|c| c.grid)
            .ok_or_else(|| format!("exterior cell `{cell_name}` not found"))?
    };
    let ground = wd
        .grid_cell(grid)
        .and_then(|c| c.land)
        .and_then(|l| load_land(wd.lo, wd.schema, l, LandParts::HEIGHTS))
        .and_then(|l| l.heights)
        .map_or(0.0, |h| h[(SIDE / 2) * SIDE + SIDE / 2]);
    let s = fnv_world::CELL_SIZE;
    Ok(Vec3::new((grid.0 as f32 + 0.5) * s, (grid.1 as f32 + 0.5) * s, ground + 400.0))
}

fn handle_sky(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(2).min(120) as u32;
    let hour_opt = params.get("hour").and_then(Value::as_f64).map(|h| h as f32);
    let freeze_opt = params.get("freeze_clock").and_then(Value::as_bool);
    let weather_opt = params.get("weather").and_then(Value::as_str);

    if let Some(h) = hour_opt {
        let wrapped = h.rem_euclid(24.0);
        if let Some(mut sky) = world.get_resource_mut::<SkyState>() {
            sky.set_hour(wrapped, true);
        }
        if let Some(mut ec) = world.get_resource_mut::<EnvironmentControl>() {
            ec.frozen_hour = wrapped;
            ec.freeze_clock = freeze_opt.unwrap_or(true);
        }
    } else if let Some(freeze) = freeze_opt {
        let cur_h = world.get_resource::<SkyState>().map_or(12.0, |s| s.hour);
        if let Some(mut ec) = world.get_resource_mut::<EnvironmentControl>() {
            ec.freeze_clock = freeze;
            if freeze {
                ec.frozen_hour = cur_h;
            }
        }
    }

    if let Some(w_str) = weather_opt {
        let trimmed = w_str.trim();
        if trimmed.eq_ignore_ascii_case("release") || trimmed.eq_ignore_ascii_case("auto") || trimmed.is_empty() {
            if let Some(mut sky) = world.get_resource_mut::<SkyState>() {
                sky.release_script_weather();
            }
            if let Some(mut ec) = world.get_resource_mut::<EnvironmentControl>() {
                ec.selected_weather = None;
            }
        } else {
            let resolved_id = resolve_weather_form_id(world, trimmed);
            match resolved_id {
                Ok(fid) => {
                    // Load full weather + imagespace adapters so arbitrary Mojave weathers work.
                    let loaded = world.get_resource::<WorldData>().and_then(|wd| {
                        let wt = fnv_world::sky::weather(wd.lo, wd.schema, fid)?;
                        let ids = fnv_world::imagespace::weather_adapters(wd.lo, wd.schema, &wt);
                        let adapters = ids.map(|id| id.and_then(|i| fnv_world::imagespace::adapter(wd.lo, wd.schema, i)));
                        Some((wt, adapters))
                    });
                    if let Some((wt, adapters)) = loaded {
                        if let Some(mut sky) = world.get_resource_mut::<SkyState>() {
                            sky.script_weather(wt, adapters, true, true);
                        }
                        if let Some(mut ec) = world.get_resource_mut::<EnvironmentControl>() {
                            ec.selected_weather = Some(fid);
                        }
                    } else if let Some(mut sky) = world.get_resource_mut::<SkyState>() {
                        sky.select_overlay_weather(Some(fid));
                        if let Some(mut ec) = world.get_resource_mut::<EnvironmentControl>() {
                            ec.selected_weather = Some(fid);
                        }
                    }
                }
                Err(e) => {
                    let _ = reply_tx.send(Err(e));
                    return None;
                }
            }
        }
    }

    let (cur_hour, cur_weather, cur_wid) = world
        .get_resource::<SkyState>()
        .map(|s| (s.hour, s.weather.edid.clone().unwrap_or_default(), format!("0x{:08X}", s.weather.form_id)))
        .unwrap_or((12.0, String::new(), String::new()));

    Some(ActiveOp::WaitFrames {
        remaining: wait_frames,
        payload: json!({
            "hour": cur_hour,
            "weather": cur_weather,
            "weather_id": cur_wid,
        }),
        reply_tx,
    })
}

fn resolve_weather_form_id(world: &World, name: &str) -> Result<u32, String> {
    if let Some(hex) = name.strip_prefix("0x").or_else(|| name.strip_prefix("0X")) {
        if let Ok(id) = u32::from_str_radix(hex, 16) {
            return Ok(id);
        }
    }
    let lower = name.to_ascii_lowercase();
    if let Some(sky) = world.get_resource::<SkyState>() {
        let avail = sky.available_weathers();
        if let Some((id, _)) = avail.iter().find(|(_, n)| n.to_ascii_lowercase() == lower) {
            return Ok(*id);
        }
        if let Some((id, _)) = avail.iter().find(|(_, n)| n.to_ascii_lowercase().contains(&lower)) {
            return Ok(*id);
        }
    }
    if let Some(wd) = world.get_resource::<WorldData>() {
        if let Some(fid) = crate::sky::find_weather(wd, name) {
            return Ok(fid);
        }
    }
    Err(format!("weather `{name}` not found"))
}

fn handle_shot(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let Some(out_dir_s) = params.get("out_dir").and_then(Value::as_str) else {
        let _ = reply_tx.send(Err("shot requires `out_dir`".to_string()));
        return None;
    };
    let out_dir = PathBuf::from(out_dir_s);
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        let _ = reply_tx.send(Err(format!("failed to create out_dir {}: {e}", out_dir.display())));
        return None;
    }
    let slug = sanitize_slug(params.get("slug").and_then(Value::as_str).unwrap_or("shot"));
    let settle_frames = params
        .get("settle_frames")
        .or_else(|| params.get("wait_frames"))
        .and_then(Value::as_u64)
        .unwrap_or(2)
        .clamp(1, 60) as u32;

    let raw_targets: Vec<String> = params
        .get("targets")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| vec!["final".to_string()]);

    let mut targets: Vec<(String, usize)> = Vec::with_capacity(raw_targets.len());
    for t in raw_targets {
        match shader_overlay::debug_view_by_name(&t) {
            Some(idx) => targets.push((t, idx)),
            None => {
                let _ = reply_tx.send(Err(format!("unknown shot target `{t}`")));
                return None;
            }
        }
    }

    let (saved_debug_idx, saved_env_override) = world
        .get_resource::<ShaderOverlayState>()
        .map(|ov| (shader_overlay::debug_view_index(&ov.config), ov.env_bend_debug_override))
        .unwrap_or((0, false));

    let first_idx = targets[0].1;
    let needs_switch = first_idx != saved_debug_idx;
    let needs_gbuf_alloc = first_idx >= 17 && surface_buffer::live_vram_snapshot().0 == 0;
    if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
        shader_overlay::apply_debug_view_index(&mut ov.config, first_idx);
        ov.env_bend_debug_override = false;
    }

    Some(ActiveOp::Shot(ShotOp {
        out_dir,
        slug,
        targets,
        index: 0,
        settle_frames,
        wait_remaining: if needs_gbuf_alloc {
            settle_frames.max(4)
        } else if needs_switch {
            settle_frames.max(2)
        } else {
            settle_frames
        },
        saved_debug_idx,
        saved_env_override,
        in_flight: None,
        captured: Map::new(),
        dims: None,
        deadline: Instant::now() + Duration::from_secs(45),
        reply_tx,
    }))
}

fn handle_shader_get(world: &World) -> Result<Value, String> {
    let ov = world
        .get_resource::<ShaderOverlayState>()
        .ok_or_else(|| "ShaderOverlayState not available".to_string())?;
    let toml_str = ov.config.to_toml();
    let parsed = toml::Value::Table(
        toml::from_str::<toml::Table>(&toml_str)
            .map_err(|e| format!("failed to parse ShaderConfig TOML: {e}"))?,
    );
    let dbg_idx = shader_overlay::debug_view_index(&ov.config);
    let gfx = world
        .get_resource::<Graphics>()
        .map(|g| Value::Object(GfxBoolKey::all_map(g)))
        .unwrap_or(Value::Null);
    Ok(json!({
        "config": shader_overlay::toml_to_json_value(&parsed),
        "graphics": gfx,
        "debug_view_index": dbg_idx,
        "debug_view_name": shader_overlay::debug_view_name(dbg_idx),
        "dirty": ov.dirty(),
    }))
}

fn handle_shader_set(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let section = params.get("section").and_then(Value::as_str).unwrap_or("").trim();
    let key = params.get("key").and_then(Value::as_str).unwrap_or("").trim();
    let Some(value) = params.get("value") else {
        let _ = reply_tx.send(Err("shader_set requires `value`".to_string()));
        return None;
    };
    let save = params.get("save").and_then(Value::as_bool).unwrap_or(false);
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(2).min(60) as u32;

    // Special virtual section: [graphics] toggles live Graphics booleans.
    if section.eq_ignore_ascii_case("graphics") {
        let Some(gk) = GfxBoolKey::from_name(key) else {
            let _ = reply_tx.send(Err(format!("unknown graphics boolean `{key}`")));
            return None;
        };
        let Some(want) = parse_json_bool(value) else {
            let _ = reply_tx.send(Err(format!("graphics.{key} expects boolean value")));
            return None;
        };
        if let Some(mut g) = world.get_resource_mut::<Graphics>() {
            gk.set(&mut g, want);
        } else {
            let _ = reply_tx.send(Err("Graphics resource not available".to_string()));
            return None;
        }
        return Some(ActiveOp::WaitFrames {
            remaining: wait_frames,
            payload: json!({ "section": "graphics", "key": key, "value": want }),
            reply_tx,
        });
    }

    // Special convenience: [debug] view = <name or index>
    if section.eq_ignore_ascii_case("debug") && key.eq_ignore_ascii_case("view") {
        let idx = value
            .as_u64()
            .map(|u| u as usize)
            .or_else(|| value.as_str().and_then(shader_overlay::debug_view_by_name));
        let Some(idx) = idx else {
            let _ = reply_tx.send(Err(format!("unknown debug view: {value}")));
            return None;
        };
        if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
            shader_overlay::apply_debug_view_index(&mut ov.config, idx);
            ov.env_bend_debug_override = false;
        }
        return Some(ActiveOp::WaitFrames {
            remaining: wait_frames,
            payload: json!({
                "section": "debug",
                "key": "view",
                "index": idx,
                "name": shader_overlay::debug_view_name(idx),
            }),
            reply_tx,
        });
    }

    let norm = {
        let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() else {
            let _ = reply_tx.send(Err("ShaderOverlayState not available".to_string()));
            return None;
        };
        match shader_overlay::set_setting_toml(&mut ov.config, section, key, value) {
            Ok(v) => {
                if save {
                    let cfg = ov.config_for_save();
                    if let Err(e) = shader_overlay::config::save_to_disk(&cfg) {
                        let _ = reply_tx.send(Err(format!("applied setting but save failed: {e}")));
                        return None;
                    }
                    ov.saved_config = cfg;
                }
                v
            }
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return None;
            }
        }
    };

    Some(ActiveOp::WaitFrames {
        remaining: wait_frames,
        payload: json!({
            "section": section,
            "key": key,
            "value": norm,
            "saved": save,
        }),
        reply_tx,
    })
}

fn handle_shader_reload_config(
    world: &mut World,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let (cfg, loaded, err) = shader_overlay::config::load_from_disk();
    if let Some(e) = err {
        let _ = reply_tx.send(Err(e));
        return None;
    }
    if let Some(mut ov) = world.get_resource_mut::<ShaderOverlayState>() {
        ov.config = cfg.clone();
        ov.saved_config = cfg.clone();
        ov.session_snapshot = cfg;
        ov.env_bend_debug_override = false;
    }
    Some(ActiveOp::WaitFrames {
        remaining: 2,
        payload: json!({ "reloaded_from_disk": loaded }),
        reply_tx,
    })
}

fn handle_profile(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
    frame_count: u64,
) -> Option<ActiveOp> {
    let Some(mut dp) = world.get_resource_mut::<DeepProbeState>() else {
        let _ = reply_tx.send(Err("DeepProbeState not available".to_string()));
        return None;
    };
    if dp.is_capturing() {
        let _ = reply_tx.send(Err("DeepProbe capture already active".to_string()));
        return None;
    }
    // Keep F9 UI closed during automated Live Studio profiling.
    dp.auto_close_menu = false;
    dp.open = false;

    let frames_opt = params.get("frames").and_then(Value::as_u64);
    let duration_s = params
        .get("duration_s")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .clamp(1, 60) as u32;

    if let Some(f) = frames_opt {
        let f = f.clamp(10, 6000);
        dp.pending_actions.push(ProbeAction::StartLive);
        Some(ActiveOp::Profile(ProfileOp {
            started: false,
            target_frames: Some(f),
            start_frame: frame_count,
            deadline: Instant::now() + Duration::from_secs(90),
            reply_tx,
        }))
    } else {
        dp.pending_actions.push(ProbeAction::StartTimed(duration_s));
        Some(ActiveOp::Profile(ProfileOp {
            started: false,
            target_frames: None,
            start_frame: frame_count,
            deadline: Instant::now() + Duration::from_secs(u64::from(duration_s) + 30),
            reply_tx,
        }))
    }
}

fn serialize_probe_summary(s: &crate::deep_probe::stats::ProbeSummary) -> Value {
    let gpu_passes: Vec<Value> = s
        .gpu_passes
        .iter()
        .take(32)
        .map(|p| {
            json!({
                "name": p.name,
                "per_frame_ms": p.per_frame_ms,
                "avg_run_ms": p.avg_run_ms,
                "p50_ms": p.p50_ms,
                "p90_ms": p.p90_ms,
                "max_ms": p.max_ms,
                "samples": p.samples,
                "is_subpass": p.is_subpass,
            })
        })
        .collect();
    let stages: Vec<Value> = s
        .stages
        .iter()
        .take(24)
        .map(|st| {
            json!({
                "name": st.name,
                "subsystem": st.subsystem,
                "avg_ms": st.avg_ms,
                "p95_ms": st.p95_ms,
                "max_ms": st.max_ms,
                "pct": st.pct,
            })
        })
        .collect();
    let fps = if s.avg_ms > 0.0 { 1000.0 / s.avg_ms } else { 0.0 };
    let low_1pct_fps = if s.low_1pct_ms > 0.0 { 1000.0 / s.low_1pct_ms } else { 0.0 };
    json!({
        "valid": s.valid,
        "frames": s.frames,
        "duration_sec": s.duration_sec,
        "fps": fps,
        "low_1pct_fps": low_1pct_fps,
        "avg_ms": s.avg_ms,
        "p50_ms": s.p50_ms,
        "p95_ms": s.p95_ms,
        "p99_ms": s.p99_ms,
        "low_1pct_ms": s.low_1pct_ms,
        "max_ms": s.max_ms,
        "main_ms": s.main_ms,
        "render_ms": s.render_ms,
        "wait_ms": s.wait_ms,
        "gpu_ms": s.gpu_ms,
        "script_ms": s.script_ms,
        "bottleneck": s.bottleneck,
        "location": s.location,
        "spike_count": s.spike_count,
        "report_path": s.report_path,
        "gpu_passes": gpu_passes,
        "stages": stages,
    })
}

fn handle_console(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let Some(line) = params.get("line").and_then(Value::as_str) else {
        let _ = reply_tx.send(Err("console requires `line`".to_string()));
        return None;
    };
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(2).min(120) as u32;
    let Some(mut console) = world.get_resource_mut::<Console>() else {
        let _ = reply_tx.send(Err("Console resource unavailable (launch with --play for console commands)".to_string()));
        return None;
    };
    let start_line_count = console.line_count();
    for raw in line.lines() {
        let t = raw.trim();
        if !t.is_empty() {
            console.queue_programmatic(t);
        }
    }
    Some(ActiveOp::Console(ConsoleOp {
        start_line_count,
        wait_after_done: wait_frames,
        deadline: Instant::now() + Duration::from_secs(20),
        reply_tx,
    }))
}

// ---------------------------------------------------------------------------
// L2 Handlers: query_scene, frame_object, inspect_pixel + 1x1 G-Buffer Pass
// ---------------------------------------------------------------------------

struct SceneItem {
    ref_id: u32,
    source: &'static str,
    edid: String,
    full_name: String,
    model: String,
    game_pos: Vec3,
    radius: f32,
    distance: f32,
    onscreen: bool,
    screen_rect: Option<[f32; 4]>,
}

fn collect_scene_items(world: &mut World, max_radius: f32, filter: Option<&str>, onscreen_only: bool, max_results: usize) -> Result<Vec<SceneItem>, String> {
    let (cam_bevy, cam_gt, cam_clone) = {
        let mut q = world.query_filtered::<(&Camera, &GlobalTransform), WorldCamera>();
        let Some((cam, gt)) = q.iter(world).next() else {
            return Err("world camera not found".to_string());
        };
        (gt.translation(), *gt, cam.clone())
    };
    let vp_size = cam_clone.logical_viewport_size().unwrap_or(Vec2::new(1920.0, 1080.0));

    // Merge ECS PickVisuals + GPU-offloaded OuterWorldGpuState instances (keyed by ref_id, nearest wins).
    let mut best_by_ref: HashMap<u32, (&'static str, Vec3, Vec3, f32)> = HashMap::new();
    {
        let mut q = world.query_filtered::<(&RefVisual, &Aabb, &GlobalTransform, &InheritedVisibility), Without<DrawOnly>>();
        for (rv, aabb, gt, vis) in q.iter(world) {
            if !vis.get() {
                continue;
            }
            let center = gt.transform_point(Vec3::from(aabb.center));
            let world_he = world_aabb_half_extents(aabb, gt);
            let dist = center.distance(cam_bevy);
            if dist <= max_radius {
                best_by_ref
                    .entry(rv.0)
                    .and_modify(|cur| {
                        if dist < cur.3 {
                            *cur = ("ecs", center, world_he, dist);
                        }
                    })
                    .or_insert(("ecs", center, world_he, dist));
            }
        }
    }
    if let Some(outer) = world.get_resource::<OuterWorldGpuState>() {
        for (dist, info) in outer.query_instances_near(cam_bevy, max_radius, max_results.saturating_mul(8).max(256)) {
            let center = 0.5 * (info.aabb_min + info.aabb_max);
            let world_he = 0.5 * (info.aabb_max - info.aabb_min).abs();
            best_by_ref
                .entry(info.ref_id)
                .and_modify(|cur| {
                    if dist < cur.3 {
                        *cur = ("outer_gpu", center, world_he, dist);
                    }
                })
                .or_insert(("outer_gpu", center, world_he, dist));
        }
    }

    let filter_lc = filter.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
    let mut items: Vec<SceneItem> = Vec::with_capacity(best_by_ref.len());
    for (ref_id, (source, center, he, dist)) in best_by_ref {
        let (edid, full_name, model) = resolve_ref_metadata(world, ref_id);
        if let Some(ref f) = filter_lc {
            let hex = format!("{ref_id:08x}");
            let hex_f = f.strip_prefix("0x").unwrap_or(f.as_str());
            let matched = hex.contains(hex_f)
                || edid.to_ascii_lowercase().contains(f)
                || full_name.to_ascii_lowercase().contains(f)
                || model.to_ascii_lowercase().contains(f);
            if !matched {
                continue;
            }
        }
        let (onscreen, rect) = project_aabb_screen(&cam_clone, &cam_gt, center, he, vp_size);
        if onscreen_only && !onscreen {
            continue;
        }
        items.push(SceneItem {
            ref_id,
            source,
            edid,
            full_name,
            model,
            game_pos: bevy_to_game(center),
            radius: he.length().max(16.0),
            distance: dist,
            onscreen,
            screen_rect: rect,
        });
    }
    items.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    items.truncate(max_results);
    Ok(items)
}

fn project_aabb_screen(
    cam: &Camera,
    cam_gt: &GlobalTransform,
    center: Vec3,
    he: Vec3,
    vp_size: Vec2,
) -> (bool, Option<[f32; 4]>) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any_in_front = false;
    for sx in [-1.0f32, 1.0] {
        for sy in [-1.0f32, 1.0] {
            for sz in [-1.0f32, 1.0] {
                let corner = center + Vec3::new(he.x * sx, he.y * sy, he.z * sz);
                if let Ok(p) = cam.world_to_viewport(cam_gt, corner) {
                    any_in_front = true;
                    min_x = min_x.min(p.x);
                    min_y = min_y.min(p.y);
                    max_x = max_x.max(p.x);
                    max_y = max_y.max(p.y);
                }
            }
        }
    }
    if !any_in_front {
        return (false, None);
    }
    let onscreen = max_x >= 0.0 && max_y >= 0.0 && min_x <= vp_size.x && min_y <= vp_size.y;
    (onscreen, Some([min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0)]))
}

fn record_sub_zstr(wd: &WorldData, form_id: u32, sig: &[u8; 4]) -> Option<String> {
    let (_, rec) = wd.lo.winner(form_id)?;
    let subs = rec.subrecords().ok()?;
    subs.iter()
        .find(|s| &s.sig == sig)
        .map(|s| decode_zstr(&s.data))
        .filter(|t| !t.is_empty())
}

fn record_sub_u32(wd: &WorldData, form_id: u32, sig: &[u8; 4]) -> Option<u32> {
    let (_, rec) = wd.lo.winner(form_id)?;
    let subs = rec.subrecords().ok()?;
    subs.iter()
        .find(|s| &s.sig == sig)
        .and_then(|s| (s.data.len() >= 4).then(|| u32::from_le_bytes([s.data[0], s.data[1], s.data[2], s.data[3]])))
}

fn resolve_ref_metadata(world: &World, ref_id: u32) -> (String, String, String) {
    let Some(wd) = world.get_resource::<WorldData>() else {
        return (String::new(), String::new(), String::new());
    };
    let mut edid = record_sub_zstr(wd, ref_id, b"EDID").unwrap_or_default();
    let base_id = record_sub_u32(wd, ref_id, b"NAME").or_else(|| {
        world
            .get_resource::<SimState>()
            .and_then(|s| s.refs.get(fnv_sim::FormId(ref_id)))
            .map(|r| r.base.0)
    });
    if edid.is_empty() {
        edid = base_id
            .and_then(|b| record_sub_zstr(wd, b, b"EDID"))
            .unwrap_or_default();
    }
    let full_name = base_id
        .and_then(|b| record_sub_zstr(wd, b, b"FULL"))
        .unwrap_or_default();
    let model = base_id
        .and_then(|b| record_sub_zstr(wd, b, b"MODL"))
        .unwrap_or_default();
    (edid, full_name, model)
}

fn decode_zstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn handle_query_scene(world: &mut World, params: &Value) -> Result<Value, String> {
    let max_radius = params.get("radius").and_then(Value::as_f64).unwrap_or(4000.0).clamp(10.0, 50_000.0) as f32;
    let filter = params.get("filter").and_then(Value::as_str);
    let onscreen_only = params.get("onscreen_only").and_then(Value::as_bool).unwrap_or(false);
    let max_results = params.get("max_results").and_then(Value::as_u64).unwrap_or(40).clamp(1, 500) as usize;
    let items = collect_scene_items(world, max_radius, filter, onscreen_only, max_results)?;
    let arr: Vec<Value> = items
        .into_iter()
        .map(|it| {
            json!({
                "ref_id": format!("0x{:08X}", it.ref_id),
                "source": it.source,
                "edid": it.edid,
                "full_name": it.full_name,
                "model": it.model,
                "pos": [it.game_pos.x, it.game_pos.y, it.game_pos.z],
                "radius": it.radius,
                "distance": it.distance,
                "onscreen": it.onscreen,
                "screen_rect": it.screen_rect,
            })
        })
        .collect();
    Ok(json!({ "count": arr.len(), "items": arr }))
}

fn handle_frame_object(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let Some(target_s) = params.get("target").and_then(Value::as_str) else {
        let _ = reply_tx.send(Err("frame_object requires `target` (FormID hex, EDID/model substring, or 'x,y,z')".to_string()));
        return None;
    };
    let dist_override = params.get("dist").and_then(Value::as_f64).map(|d| d as f32);
    let yaw_deg = params.get("yaw").or_else(|| params.get("yaw_deg")).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let pitch_deg = params.get("pitch").or_else(|| params.get("pitch_deg")).and_then(Value::as_f64).unwrap_or(-12.0).clamp(-75.0, 75.0) as f32;
    let los_check = params.get("los_check").and_then(Value::as_bool).unwrap_or(true);
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(2).min(60) as u32;

    let (target_game, target_radius, target_label) = if let Some(xyz) = parse_xyz(target_s) {
        (xyz, 100.0f32, format!("point({:.1},{:.1},{:.1})", xyz.x, xyz.y, xyz.z))
    } else {
        match collect_scene_items(world, 25_000.0, Some(target_s), false, 1) {
            Ok(items) if !items.is_empty() => {
                let it = &items[0];
                let lbl = if !it.edid.is_empty() {
                    format!("{} (0x{:08X})", it.edid, it.ref_id)
                } else {
                    format!("0x{:08X}", it.ref_id)
                };
                (it.game_pos, it.radius, lbl)
            }
            Ok(_) => {
                let _ = reply_tx.send(Err(format!("no loaded scene object matching `{target_s}`")));
                return None;
            }
            Err(e) => {
                let _ = reply_tx.send(Err(e));
                return None;
            }
        }
    };

    let base_dist = dist_override.unwrap_or_else(|| (target_radius * 2.4).clamp(140.0, 2200.0));
    let mut chosen_yaw = yaw_deg;
    let mut chosen_cam = compute_orbit_camera_game(target_game, base_dist, chosen_yaw, pitch_deg);
    let mut los_clear = true;

    if los_check {
        // Probe candidate yaw offsets if direct LOS from camera to target is obstructed by physics geometry.
        let offsets = [0.0f32, 30.0, -30.0, 60.0, -60.0, 110.0, -110.0, 180.0];
        if let Some(mut phys) = world.get_resource_mut::<PhysState>() {
            let mut filter = fnv_phys::Filter::default();
            filter.exclude_layers.insert(fnv_phys::layers::TRIGGER);
            for off in offsets {
                let cand_yaw = yaw_deg + off;
                let cand_cam = compute_orbit_camera_game(target_game, base_dist, cand_yaw, pitch_deg);
                let delta = target_game - cand_cam;
                let len = delta.length();
                if len < 1.0 {
                    continue;
                }
                let dir = delta / len;
                let hit = phys.ray([cand_cam.x, cand_cam.y, cand_cam.z], [dir.x, dir.y, dir.z], len, filter.clone());
                let blocked = hit.is_some_and(|h| h.distance < (len - target_radius.min(len * 0.5)));
                if !blocked {
                    chosen_yaw = cand_yaw;
                    chosen_cam = cand_cam;
                    los_clear = true;
                    break;
                }
                los_clear = false;
            }
        }
    }

    let to_target = (target_game - chosen_cam).normalize_or_zero();
    let heading_deg = to_target.x.atan2(to_target.y).to_degrees().rem_euclid(360.0);
    let cam_pitch_deg = to_target.z.clamp(-0.999, 0.999).asin().to_degrees();

    // In --play mode, `handle_move` sets `Player.feet`; subtract eye height so camera eye lands on `chosen_cam`.
    let move_pos = if let Some(p) = world.get_resource::<Player>() {
        Vec3::new(chosen_cam.x, chosen_cam.y, chosen_cam.z - p.eye_height)
    } else {
        chosen_cam
    };
    let move_params = json!({
        "pos": [move_pos.x, move_pos.y, move_pos.z],
        "heading": heading_deg,
        "pitch": cam_pitch_deg,
        "wait_frames": wait_frames,
    });
    let _ = target_label;
    let op = handle_move(world, &move_params, reply_tx);
    match op {
        Some(ActiveOp::WaitFrames { remaining, mut payload, reply_tx }) => {
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("target".into(), json!(target_label));
                obj.insert("target_pos".into(), json!([target_game.x, target_game.y, target_game.z]));
                obj.insert("dist".into(), json!(base_dist));
                obj.insert("orbit_yaw_deg".into(), json!(chosen_yaw));
                obj.insert("los_clear".into(), json!(los_clear));
            }
            Some(ActiveOp::WaitFrames { remaining, payload, reply_tx })
        }
        other => other,
    }
}

fn compute_orbit_camera_game(target: Vec3, dist: f32, yaw_deg: f32, pitch_deg: f32) -> Vec3 {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.to_radians();
    let horiz = dist * pitch.cos();
    let dz = -dist * pitch.sin();
    Vec3::new(target.x - horiz * yaw.sin(), target.y - horiz * yaw.cos(), target.z + dz)
}

fn parse_xyz(s: &str) -> Option<Vec3> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 3 {
        return None;
    }
    Some(Vec3::new(
        parts[0].trim().parse().ok()?,
        parts[1].trim().parse().ok()?,
        parts[2].trim().parse().ok()?,
    ))
}

fn handle_inspect_pixel(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let (vp_w, vp_h, ray_hit) = {
        let mut q = world.query_filtered::<(&Camera, &GlobalTransform), WorldCamera>();
        let Some((cam, gt)) = q.iter(world).next() else {
            let _ = reply_tx.send(Err("world camera not found".to_string()));
            return None;
        };
        let phys_sz = cam.physical_viewport_size().unwrap_or(UVec2::new(1920, 1080));
        let log_sz = cam.logical_viewport_size().unwrap_or(Vec2::new(phys_sz.x as f32, phys_sz.y as f32));
        let px = params.get("x").and_then(Value::as_u64).unwrap_or((phys_sz.x / 2) as u64) as u32;
        let py = params.get("y").and_then(Value::as_u64).unwrap_or((phys_sz.y / 2) as u64) as u32;
        let lx = (px as f32 / phys_sz.x.max(1) as f32) * log_sz.x;
        let ly = (py as f32 / phys_sz.y.max(1) as f32) * log_sz.y;
        let ray = cam.viewport_to_world(gt, Vec2::new(lx, ly)).ok();
        (phys_sz.x, phys_sz.y, ray)
    };
    let px = (params.get("x").and_then(Value::as_u64).unwrap_or((vp_w / 2) as u64) as u32).min(vp_w.saturating_sub(1));
    let py = (params.get("y").and_then(Value::as_u64).unwrap_or((vp_h / 2) as u64) as u32).min(vp_h.saturating_sub(1));

    let hit_json = ray_hit.and_then(|ray| raycast_pixel_world(world, ray));

    let prev_studio_inspect = world
        .get_resource::<SurfaceBufferLiveConsumers>()
        .is_some_and(|c| c.studio_inspect);
    let already_has_gbuf = surface_buffer::live_vram_snapshot().0 > 0;
    if let Some(mut live) = world.get_resource_mut::<SurfaceBufferLiveConsumers>() {
        live.studio_inspect = true;
    }

    let seq = {
        let mut rt = world.resource_mut::<LiveStudioRuntime>();
        let s = rt.next_inspect_seq.max(1);
        rt.next_inspect_seq = s.wrapping_add(1).max(1);
        s
    };

    Some(ActiveOp::InspectPixel(InspectPixelOp {
        px,
        py,
        seq,
        ray_hit: hit_json,
        phase: InspectPhase::Warmup(if already_has_gbuf { 1 } else { 4 }),
        prev_studio_inspect,
        deadline: Instant::now() + Duration::from_secs(10),
        reply_tx,
    }))
}

fn raycast_pixel_world(world: &mut World, ray: Ray3d) -> Option<Value> {
    let origin_bevy = ray.origin;
    let dir_bevy = *ray.direction;
    let max_dist = 32_768.0f32;

    let mut best_dist = max_dist;
    let mut best_ref: Option<u32> = None;
    let mut best_source = "none";
    let mut best_hit_game = bevy_to_game(origin_bevy);

    // 1. Physics raycast (accurate triangle/collider hits when PhysState is loaded).
    if let Some(mut phys) = world.get_resource_mut::<PhysState>() {
        let orig_g = bevy_to_game(origin_bevy);
        let dir_g = (bevy_to_game(origin_bevy + dir_bevy) - orig_g).normalize_or_zero();
        let mut filter = fnv_phys::Filter::default();
        filter.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        if let Some(hit) = phys.ray([orig_g.x, orig_g.y, orig_g.z], [dir_g.x, dir_g.y, dir_g.z], max_dist, filter) {
            best_dist = hit.distance;
            best_hit_game = Vec3::from_array(hit.point);
            best_source = "physics";
            best_ref = match hit.owner {
                fnv_phys::Owner::Ref { form_id, .. } | fnv_phys::Owner::Actor { form_id, .. } => Some(form_id),
                _ => None,
            };
        }
    }

    // 2. GPU-offloaded static outer world AABB raycast (covers explore mode & GPU-offloaded STATs).
    if let Some(outer) = world.get_resource::<OuterWorldGpuState>() {
        if let Some((t, info)) = outer.raycast_aabb(origin_bevy, dir_bevy, best_dist) {
            if t < best_dist {
                best_dist = t;
                best_ref = Some(info.ref_id);
                best_source = "outer_gpu_aabb";
                best_hit_game = bevy_to_game(origin_bevy + dir_bevy * t);
            }
        }
    }

    // 3. ECS PickVisuals AABB raycast.
    {
        let mut q = world.query_filtered::<(&RefVisual, &Aabb, &GlobalTransform, &InheritedVisibility), Without<DrawOnly>>();
        for (rv, aabb, gt, vis) in q.iter(world) {
            if !vis.get() {
                continue;
            }
            let center = gt.transform_point(Vec3::from(aabb.center));
            let he = world_aabb_half_extents(aabb, gt);
            if let Some(t) = ray_aabb_simple(origin_bevy, dir_bevy, center - he, center + he, best_dist) {
                if t < best_dist {
                    best_dist = t;
                    best_ref = Some(rv.0);
                    best_source = "ecs_aabb";
                    best_hit_game = bevy_to_game(origin_bevy + dir_bevy * t);
                }
            }
        }
    }

    if best_source == "none" {
        return None;
    }
    let (edid, full_name, model) = best_ref
        .map(|id| resolve_ref_metadata(world, id))
        .unwrap_or_default();
    Some(json!({
        "source": best_source,
        "distance": best_dist,
        "hit_pos": [best_hit_game.x, best_hit_game.y, best_hit_game.z],
        "ref_id": best_ref.map(|id| format!("0x{id:08X}")),
        "edid": edid,
        "full_name": full_name,
        "model": model,
    }))
}

fn ray_aabb_simple(origin: Vec3, dir: Vec3, mn: Vec3, mx: Vec3, max_t: f32) -> Option<f32> {
    let mut tmin = 0.0f32;
    let mut tmax = max_t;
    for a in 0..3 {
        if dir[a].abs() < 1e-8 {
            if origin[a] < mn[a] || origin[a] > mx[a] {
                return None;
            }
        } else {
            let inv = 1.0 / dir[a];
            let mut t0 = (mn[a] - origin[a]) * inv;
            let mut t1 = (mx[a] - origin[a]) * inv;
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            tmin = tmin.max(t0);
            tmax = tmax.min(t1);
            if tmax < tmin {
                return None;
            }
        }
    }
    (tmin > 1e-3 && tmin <= max_t).then_some(tmin)
}

/// Transform a local `Aabb` into conservative world-space half-extents using the full affine
/// rotation + scale matrix (Arvo's method), matching `outer_world_gpu.rs`.
fn world_aabb_half_extents(aabb: &Aabb, gt: &GlobalTransform) -> Vec3 {
    let m = gt.affine().matrix3;
    let he = Vec3::from(aabb.half_extents);
    Vec3::new(
        m.x_axis.x.abs() * he.x + m.y_axis.x.abs() * he.y + m.z_axis.x.abs() * he.z,
        m.x_axis.y.abs() * he.x + m.y_axis.y.abs() * he.y + m.z_axis.y.abs() * he.z,
        m.x_axis.z.abs() * he.x + m.y_axis.z.abs() * he.y + m.z_axis.z.abs() * he.z,
    )
}

// ---------------------------------------------------------------------------
// L2 Render-World 1x1 G-Buffer Pixel Sampler
// ---------------------------------------------------------------------------

#[derive(Resource, ExtractResource, Clone, Copy, Default)]
#[extract_app(bevy::render::RenderApp)]
struct PixelInspectRequest {
    active: bool,
    px: u32,
    py: u32,
    seq: u32,
}

#[derive(Resource, Clone)]
struct PixelInspectBuffer(Handle<ShaderBuffer>);

impl ExtractResource<RenderApp> for PixelInspectBuffer {
    type Source = PixelInspectBuffer;
    fn extract_resource(source: &Self::Source) -> Self {
        source.clone()
    }
}

#[derive(Resource, Default)]
struct PixelInspectResult {
    seq: u32,
    words: Option<[u32; INSPECT_WORDS]>,
}

#[derive(Resource)]
struct PixelInspectPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
    params_buf: Buffer,
}

fn init_inspect_buffer(mut commands: Commands, mut buffers: ResMut<Assets<ShaderBuffer>>) {
    let mut sb = ShaderBuffer::from(vec![0u32; INSPECT_WORDS]);
    sb.buffer_usage |= BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST;
    commands.insert_resource(PixelInspectBuffer(buffers.add(sb)));
}

fn init_inspect_pipeline(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    assets: Res<AssetServer>,
    device: Res<RenderDevice>,
) {
    let unfiltered = TextureSampleType::Float { filterable: false };
    let layout = BindGroupLayoutDescriptor::new(
        "nvf_live_studio_inspect_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                texture_2d(unfiltered),
                uniform_buffer_sized(false, NonZeroU64::new(16)),
                storage_buffer_sized(false, NonZeroU64::new(INSPECT_BYTES as u64)),
            ),
        ),
    );
    let pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("nvf_live_studio_inspect".into()),
        layout: vec![layout.clone()],
        shader: assets.load("embedded://nvforever/live_studio_inspect.wesl"),
        entry_point: Some("inspect_pixel".into()),
        ..default()
    });
    let params_buf = device.create_buffer(&BufferDescriptor {
        label: Some("nvf_live_studio_inspect_params"),
        size: 16,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    commands.insert_resource(PixelInspectPipeline { layout, pipeline, params_buf });
}

#[expect(clippy::too_many_arguments, reason = "Bevy injects each resource and filtered query as a system parameter")]
fn run_inspect_pixel(
    view: ViewQuery<(&NvfSurfaceBuffer, Option<&MainPassResolutionOverride>)>,
    req: Option<Res<PixelInspectRequest>>,
    buf_handle: Option<Res<PixelInspectBuffer>>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    pipe: Option<Res<PixelInspectPipeline>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    let Some(req) = req.filter(|r| r.active) else {
        return;
    };
    let (Some(pipe), Some(buf_handle)) = (pipe, buf_handle) else {
        return;
    };
    let Some(pipeline) = cache.get_compute_pipeline(pipe.pipeline) else {
        return;
    };
    let Some(out_gpu) = gpu_buffers.get(&buf_handle.0) else {
        return;
    };
    let (buffer, over) = view.into_inner();
    let (Some(s0), Some(s1), Some(s2), Some(tex0)) = (
        buffer.reader_view(0),
        buffer.reader_view(1),
        buffer.reader_view(2),
        buffer.textures.first(),
    ) else {
        return;
    };
    // Map full-window physical pixels into the top-left scaled render rect when DLSS/FSR/SGSR2
    // upscaling is active (`MainPassResolutionOverride`).
    let full = tex0.resolved.texture.size();
    let (sample_px, sample_py) = if let Some(ov) = over.filter(|o| o.0.x > 0 && o.0.y > 0 && full.width > 0 && full.height > 0) {
        let sx = ((req.px as u64 * ov.0.x as u64) / full.width as u64).min(ov.0.x.saturating_sub(1) as u64) as u32;
        let sy = ((req.py as u64 * ov.0.y as u64) / full.height as u64).min(ov.0.y.saturating_sub(1) as u64) as u32;
        (sx, sy)
    } else {
        (req.px, req.py)
    };
    let params_words: [u32; 4] = [sample_px, sample_py, req.seq, 0];
    let mut bytes = [0u8; 16];
    for (i, w) in params_words.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    queue.write_buffer(&pipe.params_buf, 0, &bytes);
    let layout = cache.get_bind_group_layout(&pipe.layout);
    let group = device.create_bind_group(
        "nvf_live_studio_inspect_bg",
        &layout,
        &BindGroupEntries::sequential((
            s0,
            s1,
            s2,
            pipe.params_buf.as_entire_binding(),
            out_gpu.buffer.as_entire_binding(),
        )),
    );
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
        label: Some("nvf_live_studio_inspect"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(1, 1, 1);
}

/// Decode the 16 `u32` words produced by `live_studio_inspect.wesl` into structured G-buffer data
/// matching `nvf-assets/src/surface_buffer.wesl` bit-for-bit.
pub(crate) fn decode_gbuffer_words(words: &[u32; INSPECT_WORDS]) -> Value {
    let t0 = [
        f32::from_bits(words[0]),
        f32::from_bits(words[1]),
        f32::from_bits(words[2]),
        f32::from_bits(words[3]),
    ];
    let t1 = [
        f32::from_bits(words[4]),
        f32::from_bits(words[5]),
        f32::from_bits(words[6]),
        f32::from_bits(words[7]),
    ];
    let t2 = [
        f32::from_bits(words[8]),
        f32::from_bits(words[9]),
        f32::from_bits(words[10]),
        f32::from_bits(words[11]),
    ];
    let width = words[12];
    let height = words[13];
    let px = words[14];
    let py = words[15];

    let normal = decode_oct_normal(t0[0], t0[1]);
    let roughness = t0[2].clamp(0.0, 1.0);
    let mark = (t0[3] * 3.0).round() as u32;
    let mark_name = match mark {
        0 => "none",
        1 => "view_cube",
        2 => "probes",
        3 => "sky_cube",
        _ => "unknown",
    };

    let refl_weight = [t1[0] * t1[0], t1[1] * t1[1], t1[2] * t1[2]];
    let flags = (t1[3] * 255.0).round() as u32;
    let flag_valid = (flags & 1) != 0;
    let flag_skin = (flags & 2) != 0;
    let flag_hair = (flags & 4) != 0;
    let flag_eye = (flags & 8) != 0;
    let flag_foliage = (flags & 16) != 0;
    let flag_emissive = (flags & 32) != 0;
    let flag_first_person = (flags & 64) != 0;
    let flag_terrain = (flags & 128) != 0;
    let has_data = flag_valid || mark != 0;
    let bounce_kind = if !flag_valid || flag_first_person || flag_emissive {
        "none"
    } else if flag_foliage {
        "foliage"
    } else {
        "solid"
    };

    let albedo_srgb = [t2[0].clamp(0.0, 1.0), t2[1].clamp(0.0, 1.0), t2[2].clamp(0.0, 1.0)];
    let albedo_linear = [
        if albedo_srgb[0] > 0.0 { albedo_srgb[0].powf(2.2) } else { 0.0 },
        if albedo_srgb[1] > 0.0 { albedo_srgb[1].powf(2.2) } else { 0.0 },
        if albedo_srgb[2] > 0.0 { albedo_srgb[2].powf(2.2) } else { 0.0 },
    ];
    let metallic = t2[3].clamp(0.0, 1.0);

    json!({
        "width": width,
        "height": height,
        "sampled_px": px,
        "sampled_py": py,
        "has_data": has_data,
        "world_normal": [normal.x, normal.y, normal.z],
        "roughness": roughness,
        "metallic": metallic,
        "albedo_srgb": albedo_srgb,
        "albedo_linear": albedo_linear,
        "reflection_mark": mark,
        "reflection_mark_name": mark_name,
        "reflection_weight": refl_weight,
        "bounce_kind": bounce_kind,
        "flags_mask": flags,
        "flags": {
            "valid": flag_valid,
            "skin": flag_skin,
            "hair": flag_hair,
            "eye": flag_eye,
            "foliage": flag_foliage,
            "emissive": flag_emissive,
            "first_person": flag_first_person,
            "terrain": flag_terrain,
        },
    })
}

fn decode_oct_normal(ex: f32, ey: f32) -> Vec3 {
    let fx = ex * 2.0 - 1.0;
    let fy = ey * 2.0 - 1.0;
    let z = 1.0 - fx.abs() - fy.abs();
    let t = (-z).clamp(0.0, 1.0);
    let sx = if fx >= 0.0 { 1.0 } else { -1.0 };
    let sy = if fy >= 0.0 { 1.0 } else { -1.0 };
    Vec3::new(fx - t * sx, fy - t * sy, z).normalize_or_zero()
}

// ---------------------------------------------------------------------------
// L3 Handlers: Live WESL/WGSL Shader Hot-Reload + Virtual Overlay UI
// ---------------------------------------------------------------------------

fn handle_reload_shaders(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let custom_root = params
        .get("src_dir")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| world.get_resource::<LiveStudioConfig>().and_then(|c| c.shader_src_dir.clone()));
    let Some(root) = custom_root else {
        let _ = reply_tx.send(Err(
            "shader source root not found; pass `src_dir` or set NVF_LIVE_STUDIO_SHADER_DIR".to_string(),
        ));
        return None;
    };
    let filter = params
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let force = params.get("force").and_then(Value::as_bool).unwrap_or(false);
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(3).min(60) as u32;

    let Some(mut shaders) = world.get_resource_mut::<Assets<Shader>>() else {
        let _ = reply_tx.send(Err("Assets<Shader> not available".to_string()));
        return None;
    };

    let ids: Vec<AssetId<Shader>> = shaders.ids().collect();
    let mut reloaded: Vec<String> = Vec::new();
    let mut skipped_patched: Vec<String> = Vec::new();
    let mut unchanged = 0usize;
    let mut skipped = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for id in ids {
        let Some(existing) = shaders.get(id) else {
            continue;
        };
        let shader_path = existing.path.clone();
        if let Some(ref f) = filter {
            if !shader_path.to_ascii_lowercase().contains(f) {
                continue;
            }
        }
        // Protect startup-patched PBR shaders (`lights.rs` patches pbr_functions/pbr_lighting in
        // memory) unless the caller explicitly sets `force: true`.
        let norm_p = shader_path.replace('\\', "/").to_ascii_lowercase();
        let is_runtime_patched = norm_p.ends_with("bevy_pbr/render/pbr_functions.wesl")
            || norm_p.ends_with("bevy_pbr/render/pbr_lighting.wesl");
        if is_runtime_patched && !force {
            skipped_patched.push(shader_path);
            continue;
        }
        let Some(disk_path) = resolve_shader_disk_path(&root, &shader_path) else {
            skipped += 1;
            continue;
        };
        let is_wesl = matches!(existing.source, Source::Wesl(_));
        let is_wgsl = matches!(existing.source, Source::Wgsl(_));
        if !is_wesl && !is_wgsl {
            skipped += 1;
            continue;
        }
        let old_src = match &existing.source {
            Source::Wesl(s) | Source::Wgsl(s) => s.as_ref(),
            _ => "",
        };
        let new_src = match std::fs::read_to_string(&disk_path) {
            Ok(s) => s,
            Err(e) => {
                errors.push(format!("{shader_path} ({}): {e}", disk_path.display()));
                continue;
            }
        };
        if !force && new_src == old_src {
            unchanged += 1;
            continue;
        }
        // Preserve shader_defs, import_path, file_dependencies, and validation mode so runtime
        // patched shaders (e.g. lights.rs pbr_functions.wesl) keep their exact bindings/defs.
        let preserved_import = existing.import_path.clone();
        let preserved_defs = existing.shader_defs.clone();
        let preserved_deps = existing.file_dependencies.clone();
        let preserved_val = existing.validate_shader.clone();

        let mut replacement = if is_wesl {
            Shader::from_wesl(new_src, shader_path.clone())
        } else {
            Shader::from_wgsl(new_src, shader_path.clone())
        };
        replacement.import_path = preserved_import;
        replacement.shader_defs = preserved_defs;
        replacement.file_dependencies = preserved_deps;
        replacement.validate_shader = preserved_val;

        if let Some(mut slot) = shaders.get_mut(id) {
            *slot = replacement;
            reloaded.push(shader_path);
        }
    }

    info!(
        "live studio: reload_shaders reloaded={} unchanged={} skipped={} errors={}",
        reloaded.len(),
        unchanged,
        skipped,
        errors.len()
    );

    Some(ActiveOp::WaitFrames {
        remaining: if reloaded.is_empty() { 0 } else { wait_frames },
        payload: json!({
            "src_dir": root.display().to_string(),
            "reloaded": reloaded,
            "reloaded_count": reloaded.len(),
            "unchanged": unchanged,
            "skipped": skipped,
            "skipped_patched": skipped_patched,
            "errors": errors,
        }),
        reply_tx,
    })
}

/// Map a Bevy shader asset path (e.g. `embedded://nvforever/sky.wesl`,
/// `embedded://nvf_assets/nif_material.wesl`, `embedded://bevy_pbr/render/pbr_functions.wesl`)
/// to its on-disk source file under the `engine/` root.
pub(crate) fn resolve_shader_disk_path(engine_root: &Path, asset_path: &str) -> Option<PathBuf> {
    let stripped = asset_path
        .strip_prefix("embedded://")
        .unwrap_or(asset_path)
        .replace('\\', "/");
    let (first, rest) = match stripped.split_once('/') {
        Some((a, b)) => (a, b),
        None => ("nvforever", stripped.as_str()),
    };

    let candidate_bases: Vec<PathBuf> = match first {
        "nvforever" => vec![engine_root.join("nvforever").join("src")],
        "nvf_assets" | "nvf-assets" => vec![engine_root.join("nvf-assets").join("src")],
        "nvf_play" | "nvf-play" => vec![engine_root.join("nvf-play").join("src")],
        "bevy_pbr" => vec![engine_root.join("vendor").join("bevy_pbr").join("src")],
        "bevy_core_pipeline" => vec![engine_root.join("vendor").join("bevy_core_pipeline").join("src")],
        "bevy_render" => vec![engine_root.join("vendor").join("bevy_render").join("src")],
        "bevy_post_process" => vec![engine_root.join("vendor").join("bevy_post_process").join("src")],
        "bevy_ui_render" => vec![engine_root.join("vendor").join("bevy_ui_render").join("src")],
        _ => vec![
            engine_root.join(first).join("src"),
            engine_root.join(first.replace('_', "-")).join("src"),
            engine_root.join("vendor").join(first).join("src"),
        ],
    };

    for base in candidate_bases {
        let direct = base.join(rest);
        if direct.is_file() {
            return Some(direct);
        }
        // Handle embedded_asset! paths whose filename sits in a direct subdirectory (e.g. pbr_dof/).
        if !rest.contains('/') {
            if let Ok(entries) = std::fs::read_dir(&base) {
                for ent in entries.flatten() {
                    if ent.file_type().is_ok_and(|t| t.is_dir()) {
                        let sub = ent.path().join(rest);
                        if sub.is_file() {
                            return Some(sub);
                        }
                    }
                }
            }
        }
    }
    None
}

fn handle_ui(
    world: &mut World,
    params: &Value,
    reply_tx: mpsc::SyncSender<Result<Value, String>>,
) -> Option<ActiveOp> {
    let action_str = params.get("action").and_then(Value::as_str).unwrap_or("tree");
    let wait_frames = params.get("wait_frames").and_then(Value::as_u64).unwrap_or(2).min(60) as u32;
    let action = match action_str.trim().to_ascii_lowercase().as_str() {
        "open" => StudioUiAction::Open {
            page: params.get("page").and_then(Value::as_str).map(ToString::to_string),
        },
        "close" => StudioUiAction::Close,
        "tree" => StudioUiAction::Tree,
        "search" => StudioUiAction::Search {
            text: params.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
        },
        "click" => StudioUiAction::Click {
            label: params.get("label").and_then(Value::as_str).map(ToString::to_string),
            x: params.get("x").and_then(Value::as_f64).map(|v| v as f32),
            y: params.get("y").and_then(Value::as_f64).map(|v| v as f32),
            dir: params.get("dir").and_then(Value::as_i64).unwrap_or(1).clamp(-1, 1) as i8,
        },
        "set" => {
            let Some(label) = params.get("label").and_then(Value::as_str) else {
                let _ = reply_tx.send(Err("ui set requires `label`".to_string()));
                return None;
            };
            let Some(val) = params.get("value").cloned() else {
                let _ = reply_tx.send(Err("ui set requires `value`".to_string()));
                return None;
            };
            StudioUiAction::Set { label: label.to_string(), value: val }
        }
        other => {
            let _ = reply_tx.send(Err(format!("unknown ui action `{other}`")));
            return None;
        }
    };

    let Some(mut bridge) = world.get_resource_mut::<StudioUiBridge>() else {
        let _ = reply_tx.send(Err("StudioUiBridge not available".to_string()));
        return None;
    };
    bridge.response = None;
    bridge.request = Some(action);
    Some(ActiveOp::Ui(UiOp {
        wait_frames: if action_str.eq_ignore_ascii_case("tree") { 0 } else { wait_frames },
        deadline: Instant::now() + Duration::from_secs(10),
        reply_tx,
    }))
}

// ---------------------------------------------------------------------------
// Small Helpers
// ---------------------------------------------------------------------------

fn sanitize_slug(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "shot".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn parse_json_bool(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| {
        v.as_str().and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "on" | "yes" => Some(true),
            "false" | "0" | "off" | "no" => Some(false),
            _ => None,
        })
    })
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_auth_rejects_bad_token_and_accepts_ping() {
        let q = Arc::new(Mutex::new(VecDeque::new()));
        let mut authed = false;
        let r1 = process_wire_line(r#"{"id":1,"token":"wrong","cmd":"ping"}"#, "secret-123", &mut authed, &q);
        assert_eq!(r1["ok"], Value::Bool(false));
        assert!(!authed);

        let r2 = process_wire_line(r#"{"id":2,"token":"secret-123","cmd":"ping"}"#, "secret-123", &mut authed, &q);
        assert_eq!(r2["ok"], Value::Bool(true));
        assert_eq!(r2["data"]["pong"], Value::Bool(true));
        assert!(authed);

        // Subsequent command on same authenticated connection does not need token repeated.
        let r3 = process_wire_line(r#"{"id":3,"cmd":"ping"}"#, "secret-123", &mut authed, &q);
        assert_eq!(r3["ok"], Value::Bool(true));
        assert_eq!(r3["id"], json!(3));
    }

    #[test]
    fn debug_view_slugs_cover_all_core_targets() {
        assert_eq!(shader_overlay::debug_view_by_name("final"), Some(0));
        assert_eq!(shader_overlay::debug_view_by_name("off"), Some(0));
        assert_eq!(shader_overlay::debug_view_by_name("bend_sss"), Some(1));
        assert_eq!(shader_overlay::debug_view_by_name("ao"), Some(2));
        assert_eq!(shader_overlay::debug_view_by_name("ssgi"), Some(3));
        assert_eq!(shader_overlay::debug_view_by_name("ssr"), Some(17));
        assert_eq!(shader_overlay::debug_view_by_name("wetness"), Some(18));
        assert_eq!(shader_overlay::debug_view_by_name("normal"), Some(19));
        assert_eq!(shader_overlay::debug_view_by_name("roughness"), Some(20));
        assert_eq!(shader_overlay::debug_view_by_name("albedo"), Some(21));
        assert_eq!(shader_overlay::debug_view_by_name("metallic"), Some(22));
        assert_eq!(shader_overlay::debug_view_by_name("flags"), Some(23));
        assert_eq!(shader_overlay::debug_view_by_name("bounce"), Some(24));
        assert_eq!(shader_overlay::debug_view_by_name("skin_sss"), Some(27));
        assert_eq!(shader_overlay::debug_view_by_name("flashlight"), Some(28));
        assert_eq!(shader_overlay::debug_view_by_name("debug:19"), Some(19));
        assert_eq!(shader_overlay::debug_view_by_name("99"), None);
    }

    #[test]
    fn set_setting_toml_updates_and_clamps_cleanly() {
        let mut cfg = shader_overlay::config::ShaderConfig::default();
        let norm = shader_overlay::set_setting_toml(&mut cfg, "bend_shadows", "shadow_contrast", &json!(2.5)).unwrap();
        assert!((norm.as_f64().unwrap() - 2.5).abs() < 1e-4);
        assert!((cfg.bend_sss.shadow_contrast - 2.5).abs() < 1e-4);

        // Out-of-range value clamps via ShaderConfig::from_toml.
        let clamped = shader_overlay::set_setting_toml(&mut cfg, "bend_shadows", "shadow_contrast", &json!(99.0)).unwrap();
        assert!(clamped.as_f64().unwrap() <= 4.0 + 1e-4);

        // Unknown section/key typo must fail rather than silently returning Ok.
        assert!(shader_overlay::set_setting_toml(&mut cfg, "bend_shadows", "nonexistent_typo_key", &json!(1.0)).is_err());
        assert!(shader_overlay::set_setting_toml(&mut cfg, "unknown_section_xyz", "foo", &json!(true)).is_err());
    }

    #[test]
    fn rotated_world_aabb_and_inside_box_raycast_guard() {
        let aabb = Aabb::from_min_max(Vec3::new(-1.0, -2.0, -3.0), Vec3::new(1.0, 2.0, 3.0));
        // 90 deg rotation around X swaps local Y and Z extents.
        let gt = GlobalTransform::from(Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)));
        let he = world_aabb_half_extents(&aabb, &gt);
        assert!((he.x - 1.0).abs() < 1e-4);
        assert!((he.y - 3.0).abs() < 1e-4);
        assert!((he.z - 2.0).abs() < 1e-4);

        // Ray starting inside an AABB must not hijack hits with t = 0.0.
        assert!(ray_aabb_simple(Vec3::ZERO, Vec3::X, Vec3::splat(-5.0), Vec3::splat(5.0), 100.0).is_none());
        // Ray starting outside hits the front face cleanly.
        let hit = ray_aabb_simple(Vec3::new(-10.0, 0.0, 0.0), Vec3::X, Vec3::splat(-5.0), Vec3::splat(5.0), 100.0);
        assert!((hit.unwrap() - 5.0).abs() < 1e-4);
    }

    #[test]
    fn decode_gbuffer_words_decodes_normal_albedo_and_flags() {
        // World normal +Z = oct (0.5, 0.5), roughness = 0.25, mark = 3 (sky_cube)
        // flags = FLAG_VALID (1) | FLAG_TERRAIN (128) = 129 -> 129/255
        // albedo sRGB = (0.5, 0.25, 1.0), metallic = 0.8
        let mut w = [0u32; INSPECT_WORDS];
        w[0] = 0.5f32.to_bits();
        w[1] = 0.5f32.to_bits();
        w[2] = 0.25f32.to_bits();
        w[3] = 1.0f32.to_bits();
        w[4] = 0.5f32.to_bits();
        w[5] = 0.0f32.to_bits();
        w[6] = 1.0f32.to_bits();
        w[7] = (129.0f32 / 255.0).to_bits();
        w[8] = 0.5f32.to_bits();
        w[9] = 0.25f32.to_bits();
        w[10] = 1.0f32.to_bits();
        w[11] = 0.8f32.to_bits();
        w[12] = 1920;
        w[13] = 1080;
        w[14] = 960;
        w[15] = 540;

        let v = decode_gbuffer_words(&w);
        assert_eq!(v["has_data"], json!(true));
        assert_eq!(v["reflection_mark"], json!(3));
        assert_eq!(v["reflection_mark_name"], json!("sky_cube"));
        assert_eq!(v["bounce_kind"], json!("solid"));
        assert_eq!(v["flags"]["valid"], json!(true));
        assert_eq!(v["flags"]["terrain"], json!(true));
        assert_eq!(v["flags"]["foliage"], json!(false));
        assert!((v["world_normal"][2].as_f64().unwrap() - 1.0).abs() < 1e-4);
        assert!((v["roughness"].as_f64().unwrap() - 0.25).abs() < 1e-4);
        assert!((v["metallic"].as_f64().unwrap() - 0.8).abs() < 1e-4);
        assert!((v["reflection_weight"][0].as_f64().unwrap() - 0.25).abs() < 1e-4);
    }

    #[test]
    fn resolve_shader_disk_path_finds_real_engine_shaders() {
        let engine_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        assert!(resolve_shader_disk_path(&engine_root, "embedded://nvforever/sky.wesl").is_some());
        assert!(resolve_shader_disk_path(&engine_root, "embedded://nvforever/live_studio_inspect.wesl").is_some());
        assert!(resolve_shader_disk_path(&engine_root, "embedded://nvf_assets/surface_buffer.wesl").is_some());
        assert!(resolve_shader_disk_path(&engine_root, "embedded://bevy_pbr/render/pbr_functions.wesl").is_some());
        assert!(resolve_shader_disk_path(&engine_root, "embedded://nvforever/does_not_exist.wesl").is_none());
    }

    #[test]
    fn live_studio_inspect_shader_validates_with_naga() {
        let src = include_str!("live_studio_inspect.wesl");
        let module = wgpu::naga::front::wgsl::parse_str(src)
            .expect("live_studio_inspect.wesl must parse as valid WGSL");
        let mut validator = wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("live_studio_inspect.wesl must validate cleanly with Naga");
    }
}
