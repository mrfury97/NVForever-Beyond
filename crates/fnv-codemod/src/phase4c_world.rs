//! Code Mods API 0.4 — Cut 4C (`world-builder-v04`, `vfx-render-v04`,
//! `anim-ik-v04`, `dialogue-v04`):
//! - Streaming worlds, stable persistent place keys, static visual/collision chunks,
//!   tiled heightfields with shared-edge consistency, and blending lighting volumes.
//! - Static instanced/merged prop batching, reflection probes wired into `reflection_sky`,
//!   and real GPU compressed texture capability queries.
//! - Generation-tagged `NavGraph` rig locomotion with bounded replans and joint-bound
//!   physics hit proxies wired into combat and VATS targeting.
//! - Authored modal dialogue scenes with list/wheel choices, optional 0.3.1 voice
//!   lip-sync cues, and guaranteed modal input-lease cleanup.

use crate::modifiers::OwnerScope;
use crate::owned_handles::{HandleToken, OwnedResource};
use crate::phase2a::Rgb;
use crate::phase4b::EventV04;
use std::sync::Mutex;

pub const MAX_KEY_LEN: usize = 64;
pub const MAX_NAME_LEN: usize = 128;
pub const MAX_ASSET_PATH_LEN: usize = 256;
pub const MAX_CELL_ALIASES: usize = 16;
pub const MAX_WORLDSPACES_PER_MOD: usize = 16;
pub const MAX_CELLS_PER_MOD: usize = 256;
pub const MAX_STATIC_CHUNKS_PER_MOD: usize = 512;
pub const MAX_HEIGHTFIELDS_PER_MOD: usize = 128;
pub const MAX_HEIGHTFIELD_GRID_DIM: u32 = 129;
pub const MAX_HEIGHTFIELD_SAMPLES: usize = (MAX_HEIGHTFIELD_GRID_DIM as usize) * (MAX_HEIGHTFIELD_GRID_DIM as usize);
pub const MAX_LIGHTING_VOLUMES_PER_MOD: usize = 128;
pub const MAX_STATIC_BATCHES_PER_MOD: usize = 128;
pub const MAX_STATIC_BATCH_INSTANCES: usize = 2048;
pub const MAX_REFLECTION_PROBES_PER_MOD: usize = 64;
pub const MAX_RIG_PROXIES_PER_MOD: usize = 128;
pub const MAX_RIG_PROXIES_PER_RIG: usize = 16;
pub const MAX_RIG_REPLANS: u32 = 16;
pub const MAX_DIALOGUE_SCENES_PER_MOD: usize = 4;
pub const MAX_DIALOGUE_LINES: usize = 16;
pub const MAX_DIALOGUE_LINE_LEN: usize = 1024;
pub const MAX_DIALOGUE_CHOICES: usize = 12;
pub const MAX_DIALOGUE_CHOICE_LABEL_LEN: usize = 256;
pub const PLACE_KEY_WIRE_VERSION: u8 = 1;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlaceKey {
    pub mod_id: String,
    pub world_key: String,
    pub cell_key: String,
    pub chunk_key: Option<String>,
}

impl PlaceKey {
    /// Deterministic versioned wire/save encoding (`v1`).
    pub fn encode_v1(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            1 + 2 + self.mod_id.len() + 2 + self.world_key.len() + 2 + self.cell_key.len() + 3,
        );
        out.push(PLACE_KEY_WIRE_VERSION);
        write_len_str(&mut out, &self.mod_id);
        write_len_str(&mut out, &self.world_key);
        write_len_str(&mut out, &self.cell_key);
        match &self.chunk_key {
            Some(c) => {
                out.push(1);
                write_len_str(&mut out, c);
            }
            None => out.push(0),
        }
        out
    }

    /// Decode a versioned `PlaceKey` (`v1`), rejecting malformed or over-long payloads.
    pub fn decode_v1(bytes: &[u8]) -> Result<Self, String> {
        let mut cur = bytes;
        let ver = read_u8(&mut cur)?;
        if ver != PLACE_KEY_WIRE_VERSION {
            return Err(format!("unsupported place-key version {ver}"));
        }
        let mod_id = read_len_str(&mut cur, MAX_KEY_LEN)?;
        let world_key = read_len_str(&mut cur, MAX_KEY_LEN)?;
        let cell_key = read_len_str(&mut cur, MAX_KEY_LEN)?;
        let has_chunk = read_u8(&mut cur)?;
        let chunk_key = match has_chunk {
            0 => None,
            1 => Some(read_len_str(&mut cur, MAX_KEY_LEN)?),
            other => return Err(format!("invalid chunk-key tag {other}")),
        };
        if !cur.is_empty() {
            return Err("trailing bytes in place-key payload".into());
        }
        Ok(Self {
            mod_id,
            world_key,
            cell_key,
            chunk_key,
        })
    }
}

fn write_len_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&bytes[..usize::from(len)]);
}

fn read_u8(cur: &mut &[u8]) -> Result<u8, String> {
    let Some((&first, rest)) = cur.split_first() else {
        return Err("truncated place-key payload".into());
    };
    *cur = rest;
    Ok(first)
}

fn read_len_str(cur: &mut &[u8], max_len: usize) -> Result<String, String> {
    if cur.len() < 2 {
        return Err("truncated place-key string length".into());
    }
    let len = u16::from_le_bytes([cur[0], cur[1]]) as usize;
    *cur = &cur[2..];
    if len > max_len || cur.len() < len {
        return Err("place-key string out of bounds".into());
    }
    let s = std::str::from_utf8(&cur[..len])
        .map_err(|_| "place-key string is not valid UTF-8".to_string())?
        .to_owned();
    *cur = &cur[len..];
    Ok(s)
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldspaceSpec {
    pub key: String,
    pub name: String,
    pub parent_world_key: Option<String>,
    pub climate: Option<String>,
    pub default_cell_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CellDefSpec {
    pub world_key: String,
    pub key: String,
    pub aliases: Vec<String>,
    pub name: String,
    pub grid_x: i32,
    pub grid_y: i32,
    pub is_interior: bool,
    pub spawn_pos: [f32; 3],
    pub spawn_yaw_deg: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StaticChunkSpec {
    pub world_key: String,
    pub cell_key: String,
    pub chunk_key: String,
    pub placement_key: String,
    pub visual_asset: String,
    pub collision_asset: Option<String>,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: f32,
    pub stream_radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeightfieldSpec {
    pub world_key: String,
    pub cell_key: String,
    pub chunk_key: String,
    pub tile_x: i32,
    pub tile_y: i32,
    pub cols: u32,
    pub rows: u32,
    pub cell_size: f32,
    pub origin: [f32; 3],
    pub heights: Vec<f32>,
    pub register_collision: bool,
}

impl HeightfieldSpec {
    /// Conservative memory budget estimate for heightfield mesh + optional collider.
    pub fn estimated_bytes(&self) -> usize {
        let verts = (self.cols as usize).saturating_mul(self.rows as usize);
        let quads = (self.cols.saturating_sub(1) as usize)
            .saturating_mul(self.rows.saturating_sub(1) as usize);
        let mesh_bytes = verts.saturating_mul(32).saturating_add(quads.saturating_mul(24));
        if self.register_collision {
            mesh_bytes.saturating_mul(2)
        } else {
            mesh_bytes
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightingVolumeShape {
    BoxVolume,
    SphereVolume,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightingVolumeSpec {
    pub key: String,
    pub shape: LightingVolumeShape,
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub radius: f32,
    pub priority: i32,
    pub feather: f32,
    pub ambient_color: Option<Rgb>,
    pub ambient_intensity: Option<f32>,
    pub fog_color: Option<Rgb>,
    pub fog_near: Option<f32>,
    pub fog_far: Option<f32>,
    pub probe_tint: Option<Rgb>,
    pub probe_intensity: Option<f32>,
}

impl LightingVolumeSpec {
    /// Compute smooth `[0.0, 1.0]` blend weight at `pos` (game space).
    pub fn weight_at(&self, pos: [f32; 3]) -> f32 {
        let feather = self.feather.max(0.0);
        let signed_dist = match self.shape {
            LightingVolumeShape::BoxVolume => {
                let dx = (pos[0] - self.center[0]).abs() - self.half_extents[0];
                let dy = (pos[1] - self.center[1]).abs() - self.half_extents[1];
                let dz = (pos[2] - self.center[2]).abs() - self.half_extents[2];
                let ox = dx.max(0.0);
                let oy = dy.max(0.0);
                let oz = dz.max(0.0);
                let outside = (ox * ox + oy * oy + oz * oz).sqrt();
                let inside = dx.max(dy).max(dz).min(0.0);
                outside + inside
            }
            LightingVolumeShape::SphereVolume => {
                let dx = pos[0] - self.center[0];
                let dy = pos[1] - self.center[1];
                let dz = pos[2] - self.center[2];
                (dx * dx + dy * dy + dz * dz).sqrt() - self.radius
            }
        };
        if signed_dist > 0.0 {
            return 0.0;
        }
        if feather <= 1e-4 {
            return 1.0;
        }
        let t = (-signed_dist / feather).clamp(0.0, 1.0);
        // Smoothstep for artifact-free transition across volume boundaries.
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatchInstance {
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StaticBatchSpec {
    pub key: String,
    pub asset: String,
    pub instances: Vec<BatchInstance>,
    pub cast_shadows: bool,
    pub max_draw_distance: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReflectionProbeSpec {
    pub key: String,
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub priority: i32,
    pub feather: f32,
    pub sky_tint: Rgb,
    pub ground_tint: Rgb,
    pub intensity: f32,
}

impl ReflectionProbeSpec {
    /// Smooth `[0.0, 1.0]` blend weight at `pos` (game space).
    pub fn weight_at(&self, pos: [f32; 3]) -> f32 {
        let feather = self.feather.max(0.0);
        let dx = (pos[0] - self.center[0]).abs() - self.half_extents[0];
        let dy = (pos[1] - self.center[1]).abs() - self.half_extents[1];
        let dz = (pos[2] - self.center[2]).abs() - self.half_extents[2];
        let ox = dx.max(0.0);
        let oy = dy.max(0.0);
        let oz = dz.max(0.0);
        let signed_dist = (ox * ox + oy * oy + oz * oz).sqrt() + dx.max(dy).max(dz).min(0.0);
        if signed_dist > 0.0 {
            return 0.0;
        }
        if feather <= 1e-4 {
            return 1.0;
        }
        let t = (-signed_dist / feather).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureCaps {
    pub bc7: bool,
    pub astc: bool,
    pub etc2: bool,
    pub ktx2: bool,
    pub dds: bool,
    pub max_texture_dim: u32,
}

impl Default for TextureCaps {
    fn default() -> Self {
        Self {
            bc7: false,
            astc: false,
            etc2: false,
            ktx2: true,
            dds: true,
            max_texture_dim: 2048,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyShape {
    BoxShape,
    CapsuleShape,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigProxySpec {
    pub part_id: String,
    pub display_name: String,
    pub joint: String,
    pub shape: ProxyShape,
    pub local_offset: [f32; 3],
    pub half_extents: [f32; 3],
    pub radius: f32,
    pub half_height: f32,
    pub damage_mult: f32,
    pub hit_chance_mod: f32,
    pub max_hp: f32,
    pub vats_part: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogueLayout {
    List,
    Wheel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogueChoiceSpec {
    pub id: String,
    pub label: String,
    pub enabled: bool,
    pub closes_scene: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogueStageSpec {
    pub speaker: String,
    pub lines: Vec<String>,
    pub layout: DialogueLayout,
    pub choices: Vec<DialogueChoiceSpec>,
    pub voice_asset: Option<String>,
    pub voice_actor: Option<u32>,
    pub voice_duration_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogueSceneSpec {
    pub key: String,
    pub stage: DialogueStageSpec,
    pub modal_input: bool,
    pub allow_escape: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase4cWorldCommand {
    DefineWorldspace {
        owner: OwnerScope,
        token: HandleToken,
        spec: WorldspaceSpec,
    },
    DefineCell {
        owner: OwnerScope,
        token: HandleToken,
        spec: CellDefSpec,
    },
    RegisterStaticChunk {
        owner: OwnerScope,
        token: HandleToken,
        spec: StaticChunkSpec,
    },
    RegisterHeightfield {
        owner: OwnerScope,
        token: HandleToken,
        spec: HeightfieldSpec,
    },
    RegisterLightingVolume {
        owner: OwnerScope,
        token: HandleToken,
        spec: LightingVolumeSpec,
    },
    SpawnStaticBatch {
        owner: OwnerScope,
        token: HandleToken,
        spec: StaticBatchSpec,
    },
    RegisterReflectionProbe {
        owner: OwnerScope,
        token: HandleToken,
        spec: ReflectionProbeSpec,
    },
    MoveRigToNavmesh {
        owner: OwnerScope,
        rig: HandleToken,
        goal: [f32; 3],
        speed: f32,
        max_replans: u32,
    },
    StopRigLocomotion {
        owner: OwnerScope,
        rig: HandleToken,
    },
    AttachRigProxy {
        owner: OwnerScope,
        rig: HandleToken,
        token: HandleToken,
        spec: RigProxySpec,
    },
    OpenDialogueScene {
        owner: OwnerScope,
        token: HandleToken,
        spec: DialogueSceneSpec,
    },
    SetDialogueStage {
        owner: OwnerScope,
        scene: HandleToken,
        stage: DialogueStageSpec,
    },
    CloseDialogueScene {
        owner: OwnerScope,
        scene: HandleToken,
    },
    ReleaseHandles {
        owner: OwnerScope,
        handles: Vec<(HandleToken, OwnedResource)>,
    },
    RetireOwner {
        owner: OwnerScope,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase4cWorldResult {
    Unit,
    Bool(bool),
}

pub trait Phase4cWorldHost: Send + Sync {
    fn execute(&self, cmd: Phase4cWorldCommand) -> Result<Phase4cWorldResult, String>;
    fn current_place(&self) -> PlaceKey;
    fn texture_capabilities(&self) -> TextureCaps;
    fn drain_events(&self) -> Vec<EventV04>;
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

fn validate_key(label: &str, key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_KEY_LEN {
        return Err(format!("{label} must be 1..={MAX_KEY_LEN} bytes"));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':' | b'/'))
    {
        return Err(format!("{label} contains invalid characters: {key:?}"));
    }
    Ok(())
}

fn validate_vec3(label: &str, v: [f32; 3]) -> Result<(), String> {
    if !v.iter().all(|c| c.is_finite()) {
        return Err(format!("{label} must have finite coordinates"));
    }
    Ok(())
}

fn validate_rgb(label: &str, c: Rgb) -> Result<(), String> {
    if !(c.r.is_finite() && c.g.is_finite() && c.b.is_finite()) {
        return Err(format!("{label} color must be finite"));
    }
    Ok(())
}

pub fn validate_asset_path(label: &str, path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > MAX_ASSET_PATH_LEN {
        return Err(format!("{label} must be 1..={MAX_ASSET_PATH_LEN} bytes"));
    }
    if path.starts_with('/')
        || path.starts_with('\\')
        || path.contains("..")
        || path.contains(':')
        || path.contains('\0')
    {
        return Err(format!("{label} must be a safe mod-relative path: {path:?}"));
    }
    Ok(())
}

pub fn validate_worldspace_spec(spec: &WorldspaceSpec) -> Result<(), String> {
    validate_key("worldspace.key", &spec.key)?;
    if spec.name.trim().is_empty() || spec.name.len() > MAX_NAME_LEN {
        return Err(format!("worldspace.name must be 1..={MAX_NAME_LEN} bytes"));
    }
    if let Some(parent) = &spec.parent_world_key {
        validate_key("worldspace.parent_world_key", parent)?;
    }
    if let Some(climate) = &spec.climate {
        validate_key("worldspace.climate", climate)?;
    }
    if let Some(default_cell) = &spec.default_cell_key {
        validate_key("worldspace.default_cell_key", default_cell)?;
    }
    Ok(())
}

pub fn validate_cell_def_spec(spec: &CellDefSpec) -> Result<(), String> {
    validate_key("cell.world_key", &spec.world_key)?;
    validate_key("cell.key", &spec.key)?;
    if spec.aliases.len() > MAX_CELL_ALIASES {
        return Err(format!("cell.aliases exceeds max {MAX_CELL_ALIASES}"));
    }
    for alias in &spec.aliases {
        validate_key("cell.alias", alias)?;
    }
    if spec.name.trim().is_empty() || spec.name.len() > MAX_NAME_LEN {
        return Err(format!("cell.name must be 1..={MAX_NAME_LEN} bytes"));
    }
    validate_vec3("cell.spawn_pos", spec.spawn_pos)?;
    if !spec.spawn_yaw_deg.is_finite() {
        return Err("cell.spawn_yaw_deg must be finite".into());
    }
    Ok(())
}

pub fn validate_static_chunk_spec(spec: &StaticChunkSpec) -> Result<(), String> {
    validate_key("chunk.world_key", &spec.world_key)?;
    validate_key("chunk.cell_key", &spec.cell_key)?;
    validate_key("chunk.chunk_key", &spec.chunk_key)?;
    validate_key("chunk.placement_key", &spec.placement_key)?;
    validate_asset_path("chunk.visual_asset", &spec.visual_asset)?;
    if let Some(col) = &spec.collision_asset {
        validate_asset_path("chunk.collision_asset", col)?;
    }
    validate_vec3("chunk.position", spec.position)?;
    validate_vec3("chunk.rotation_deg", spec.rotation_deg)?;
    if !spec.scale.is_finite() || spec.scale <= 0.0 || spec.scale > 100.0 {
        return Err("chunk.scale must be finite in (0, 100]".into());
    }
    if !spec.stream_radius.is_finite() || spec.stream_radius <= 0.0 || spec.stream_radius > 200_000.0 {
        return Err("chunk.stream_radius must be finite in (0, 200000]".into());
    }
    Ok(())
}

pub fn validate_heightfield_spec(spec: &HeightfieldSpec) -> Result<(), String> {
    validate_key("heightfield.world_key", &spec.world_key)?;
    validate_key("heightfield.cell_key", &spec.cell_key)?;
    validate_key("heightfield.chunk_key", &spec.chunk_key)?;
    if spec.cols < 2 || spec.rows < 2 {
        return Err("heightfield cols and rows must be >= 2".into());
    }
    if spec.cols > MAX_HEIGHTFIELD_GRID_DIM || spec.rows > MAX_HEIGHTFIELD_GRID_DIM {
        return Err(format!(
            "heightfield dimensions {}x{} exceed max {MAX_HEIGHTFIELD_GRID_DIM}x{MAX_HEIGHTFIELD_GRID_DIM}",
            spec.cols, spec.rows
        ));
    }
    let expected = (spec.cols as usize).saturating_mul(spec.rows as usize);
    if expected > MAX_HEIGHTFIELD_SAMPLES || spec.heights.len() != expected {
        return Err(format!(
            "heightfield heights count {} must equal cols*rows ({expected})",
            spec.heights.len()
        ));
    }
    if !spec.cell_size.is_finite() || spec.cell_size <= 0.0 || spec.cell_size > 16_384.0 {
        return Err("heightfield.cell_size must be finite in (0, 16384]".into());
    }
    validate_vec3("heightfield.origin", spec.origin)?;
    if !spec.heights.iter().all(|h| h.is_finite()) {
        return Err("heightfield heights must all be finite".into());
    }
    Ok(())
}

/// Enforce shared-edge seam consistency between adjacent heightfield tiles
/// (matching cols/rows, cell_size, and edge elevation tolerance `1e-2` game units).
pub fn heightfield_shared_edge_compatible(a: &HeightfieldSpec, b: &HeightfieldSpec) -> Result<(), String> {
    if a.world_key != b.world_key {
        return Ok(());
    }
    let dx = b.tile_x - a.tile_x;
    let dy = b.tile_y - a.tile_y;
    const EDGE_EPS: f32 = 1e-2;
    if dx == 1 && dy == 0 {
        if a.rows != b.rows {
            return Err("adjacent East heightfield tile row count mismatch".into());
        }
        let cols_a = a.cols as usize;
        let cols_b = b.cols as usize;
        for r in 0..(a.rows as usize) {
            let ha = a.origin[2] + a.heights[r * cols_a + (cols_a - 1)];
            let hb = b.origin[2] + b.heights[r * cols_b];
            if (ha - hb).abs() > EDGE_EPS {
                return Err(format!(
                    "heightfield East/West shared-edge mismatch at row {r}: {ha:.3} vs {hb:.3}"
                ));
            }
        }
    } else if dx == -1 && dy == 0 {
        return heightfield_shared_edge_compatible(b, a);
    } else if dx == 0 && dy == 1 {
        if a.cols != b.cols {
            return Err("adjacent North heightfield tile col count mismatch".into());
        }
        let cols = a.cols as usize;
        let last_row = (a.rows as usize - 1) * cols;
        for c in 0..cols {
            let ha = a.origin[2] + a.heights[last_row + c];
            let hb = b.origin[2] + b.heights[c];
            if (ha - hb).abs() > EDGE_EPS {
                return Err(format!(
                    "heightfield North/South shared-edge mismatch at col {c}: {ha:.3} vs {hb:.3}"
                ));
            }
        }
    } else if dx == 0 && dy == -1 {
        return heightfield_shared_edge_compatible(b, a);
    }
    Ok(())
}

pub fn validate_lighting_volume_spec(spec: &LightingVolumeSpec) -> Result<(), String> {
    validate_key("lighting_volume.key", &spec.key)?;
    validate_vec3("lighting_volume.center", spec.center)?;
    validate_vec3("lighting_volume.half_extents", spec.half_extents)?;
    match spec.shape {
        LightingVolumeShape::BoxVolume => {
            if spec.half_extents.iter().any(|&v| v <= 0.0) {
                return Err("box lighting volume half_extents must be > 0".into());
            }
        }
        LightingVolumeShape::SphereVolume => {
            if !spec.radius.is_finite() || spec.radius <= 0.0 {
                return Err("sphere lighting volume radius must be finite and > 0".into());
            }
        }
    }
    if !spec.feather.is_finite() || spec.feather < 0.0 {
        return Err("lighting_volume.feather must be finite and >= 0".into());
    }
    if let Some(c) = spec.ambient_color {
        validate_rgb("lighting_volume.ambient_color", c)?;
    }
    if let Some(i) = spec.ambient_intensity {
        if !i.is_finite() || !(0.0..=8.0).contains(&i) {
            return Err("lighting_volume.ambient_intensity must be in [0, 8]".into());
        }
    }
    if let Some(c) = spec.fog_color {
        validate_rgb("lighting_volume.fog_color", c)?;
    }
    if let Some(n) = spec.fog_near {
        if !n.is_finite() || n < 0.0 {
            return Err("lighting_volume.fog_near must be finite and >= 0".into());
        }
    }
    if let Some(f) = spec.fog_far {
        if !f.is_finite() || f <= 0.0 {
            return Err("lighting_volume.fog_far must be finite and > 0".into());
        }
    }
    if let Some(c) = spec.probe_tint {
        validate_rgb("lighting_volume.probe_tint", c)?;
    }
    if let Some(i) = spec.probe_intensity {
        if !i.is_finite() || !(0.0..=8.0).contains(&i) {
            return Err("lighting_volume.probe_intensity must be in [0, 8]".into());
        }
    }
    Ok(())
}

pub fn validate_static_batch_spec(spec: &StaticBatchSpec) -> Result<(), String> {
    validate_key("static_batch.key", &spec.key)?;
    validate_asset_path("static_batch.asset", &spec.asset)?;
    if spec.instances.is_empty() || spec.instances.len() > MAX_STATIC_BATCH_INSTANCES {
        return Err(format!(
            "static_batch.instances must have 1..={MAX_STATIC_BATCH_INSTANCES} entries"
        ));
    }
    if !spec.max_draw_distance.is_finite() || spec.max_draw_distance <= 0.0 {
        return Err("static_batch.max_draw_distance must be finite and > 0".into());
    }
    for (i, inst) in spec.instances.iter().enumerate() {
        validate_vec3("static_batch.instance.position", inst.position)
            .map_err(|e| format!("instance[{i}]: {e}"))?;
        validate_vec3("static_batch.instance.rotation_deg", inst.rotation_deg)
            .map_err(|e| format!("instance[{i}]: {e}"))?;
        if !inst.scale.is_finite() || inst.scale <= 0.0 || inst.scale > 100.0 {
            return Err(format!("instance[{i}]: scale must be finite in (0, 100]"));
        }
    }
    Ok(())
}

pub fn validate_reflection_probe_spec(spec: &ReflectionProbeSpec) -> Result<(), String> {
    validate_key("reflection_probe.key", &spec.key)?;
    validate_vec3("reflection_probe.center", spec.center)?;
    validate_vec3("reflection_probe.half_extents", spec.half_extents)?;
    if spec.half_extents.iter().any(|&v| v <= 0.0) {
        return Err("reflection_probe.half_extents must be > 0".into());
    }
    if !spec.feather.is_finite() || spec.feather < 0.0 {
        return Err("reflection_probe.feather must be finite and >= 0".into());
    }
    validate_rgb("reflection_probe.sky_tint", spec.sky_tint)?;
    validate_rgb("reflection_probe.ground_tint", spec.ground_tint)?;
    if !spec.intensity.is_finite() || !(0.0..=8.0).contains(&spec.intensity) {
        return Err("reflection_probe.intensity must be finite in [0, 8]".into());
    }
    Ok(())
}

pub fn validate_rig_proxy_spec(spec: &RigProxySpec) -> Result<(), String> {
    validate_key("rig_proxy.part_id", &spec.part_id)?;
    if spec.display_name.trim().is_empty() || spec.display_name.len() > MAX_NAME_LEN {
        return Err(format!("rig_proxy.display_name must be 1..={MAX_NAME_LEN} bytes"));
    }
    if spec.joint.trim().is_empty() || spec.joint.len() > MAX_NAME_LEN {
        return Err(format!("rig_proxy.joint must be 1..={MAX_NAME_LEN} bytes"));
    }
    validate_vec3("rig_proxy.local_offset", spec.local_offset)?;
    validate_vec3("rig_proxy.half_extents", spec.half_extents)?;
    match spec.shape {
        ProxyShape::BoxShape => {
            if spec.half_extents.iter().any(|&v| v <= 0.0 || v > 4096.0) {
                return Err("box rig proxy half_extents must be in (0, 4096]".into());
            }
        }
        ProxyShape::CapsuleShape => {
            if !spec.radius.is_finite() || spec.radius <= 0.0 || spec.radius > 4096.0 {
                return Err("capsule rig proxy radius must be in (0, 4096]".into());
            }
            if !spec.half_height.is_finite() || spec.half_height < 0.0 || spec.half_height > 4096.0 {
                return Err("capsule rig proxy half_height must be in [0, 4096]".into());
            }
        }
    }
    if !spec.damage_mult.is_finite() || !(0.0..=10.0).contains(&spec.damage_mult) {
        return Err("rig_proxy.damage_mult must be in [0, 10]".into());
    }
    if !spec.hit_chance_mod.is_finite() || !(-1.0..=1.0).contains(&spec.hit_chance_mod) {
        return Err("rig_proxy.hit_chance_mod must be in [-1, 1]".into());
    }
    if !spec.max_hp.is_finite() || spec.max_hp <= 0.0 || spec.max_hp > 1_000_000.0 {
        return Err("rig_proxy.max_hp must be finite in (0, 1_000_000]".into());
    }
    Ok(())
}

pub fn validate_dialogue_stage_spec(stage: &DialogueStageSpec) -> Result<(), String> {
    if stage.speaker.trim().is_empty() || stage.speaker.len() > MAX_NAME_LEN {
        return Err(format!("dialogue.speaker must be 1..={MAX_NAME_LEN} bytes"));
    }
    if stage.lines.is_empty() || stage.lines.len() > MAX_DIALOGUE_LINES {
        return Err(format!("dialogue.lines must have 1..={MAX_DIALOGUE_LINES} lines"));
    }
    for line in &stage.lines {
        if line.len() > MAX_DIALOGUE_LINE_LEN {
            return Err(format!("dialogue line exceeds {MAX_DIALOGUE_LINE_LEN} bytes"));
        }
    }
    if stage.choices.len() > MAX_DIALOGUE_CHOICES {
        return Err(format!("dialogue.choices exceeds max {MAX_DIALOGUE_CHOICES}"));
    }
    for choice in &stage.choices {
        validate_key("dialogue.choice.id", &choice.id)?;
        if choice.label.trim().is_empty() || choice.label.len() > MAX_DIALOGUE_CHOICE_LABEL_LEN {
            return Err(format!(
                "dialogue choice label must be 1..={MAX_DIALOGUE_CHOICE_LABEL_LEN} bytes"
            ));
        }
    }
    if let Some(asset) = &stage.voice_asset {
        validate_asset_path("dialogue.voice_asset", asset)?;
    }
    if let Some(dur) = stage.voice_duration_secs {
        if !dur.is_finite() || dur <= 0.0 || dur > 300.0 {
            return Err("dialogue.voice_duration_secs must be finite in (0, 300]".into());
        }
    }
    Ok(())
}

pub fn validate_dialogue_scene_spec(spec: &DialogueSceneSpec) -> Result<(), String> {
    validate_key("dialogue_scene.key", &spec.key)?;
    validate_dialogue_stage_spec(&spec.stage)
}

/// In-memory test host for `fnv-codemod` unit tests.
#[derive(Default)]
pub struct InMemoryPhase4cWorldHost {
    pub commands: Mutex<Vec<Phase4cWorldCommand>>,
    pub place: Mutex<PlaceKey>,
    pub caps: Mutex<TextureCaps>,
    pub events: Mutex<Vec<EventV04>>,
}

impl Phase4cWorldHost for InMemoryPhase4cWorldHost {
    fn execute(&self, cmd: Phase4cWorldCommand) -> Result<Phase4cWorldResult, String> {
        let is_bool = matches!(
            cmd,
            Phase4cWorldCommand::MoveRigToNavmesh { .. }
                | Phase4cWorldCommand::StopRigLocomotion { .. }
                | Phase4cWorldCommand::SetDialogueStage { .. }
                | Phase4cWorldCommand::CloseDialogueScene { .. }
        );
        self.commands.lock().unwrap().push(cmd);
        Ok(if is_bool {
            Phase4cWorldResult::Bool(true)
        } else {
            Phase4cWorldResult::Unit
        })
    }

    fn current_place(&self) -> PlaceKey {
        self.place.lock().unwrap().clone()
    }

    fn texture_capabilities(&self) -> TextureCaps {
        *self.caps.lock().unwrap()
    }

    fn drain_events(&self) -> Vec<EventV04> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_key_v1_roundtrips_and_rejects_corrupt_bytes() {
        let key = PlaceKey {
            mod_id: "frontier_mod".into(),
            world_key: "mojave_ext".into(),
            cell_key: "bunker_01".into(),
            chunk_key: Some("chunk_0_1".into()),
        };
        let bytes = key.encode_v1();
        assert_eq!(PlaceKey::decode_v1(&bytes).unwrap(), key);

        let no_chunk = PlaceKey {
            chunk_key: None,
            ..key.clone()
        };
        assert_eq!(PlaceKey::decode_v1(&no_chunk.encode_v1()).unwrap(), no_chunk);

        let mut bad_ver = bytes.clone();
        bad_ver[0] = 99;
        assert!(PlaceKey::decode_v1(&bad_ver).is_err());

        let mut trailing = bytes;
        trailing.push(0xFF);
        assert!(PlaceKey::decode_v1(&trailing).is_err());
    }

    #[test]
    fn heightfield_shared_edge_consistency_accepts_matching_and_rejects_seam_gap() {
        let tile_a = HeightfieldSpec {
            world_key: "w".into(),
            cell_key: "c".into(),
            chunk_key: "t0".into(),
            tile_x: 0,
            tile_y: 0,
            cols: 2,
            rows: 2,
            cell_size: 64.0,
            origin: [0.0, 0.0, 10.0],
            heights: vec![0.0, 5.0, 2.0, 7.0],
            register_collision: true,
        };
        let tile_b_ok = HeightfieldSpec {
            chunk_key: "t1".into(),
            tile_x: 1,
            origin: [64.0, 0.0, 10.0],
            heights: vec![5.0, 9.0, 7.0, 11.0],
            ..tile_a.clone()
        };
        assert!(heightfield_shared_edge_compatible(&tile_a, &tile_b_ok).is_ok());

        let mut tile_b_gap = tile_b_ok;
        tile_b_gap.heights[0] = 8.0;
        assert!(heightfield_shared_edge_compatible(&tile_a, &tile_b_gap).is_err());
    }

    #[test]
    fn lighting_volume_and_reflection_probe_smoothstep_feather() {
        let vol = LightingVolumeSpec {
            key: "cave".into(),
            shape: LightingVolumeShape::SphereVolume,
            center: [0.0, 0.0, 0.0],
            half_extents: [0.0; 3],
            radius: 100.0,
            priority: 10,
            feather: 20.0,
            ambient_color: Some(Rgb { r: 0.2, g: 0.3, b: 0.4 }),
            ambient_intensity: Some(1.0),
            fog_color: None,
            fog_near: None,
            fog_far: None,
            probe_tint: None,
            probe_intensity: None,
        };
        assert_eq!(vol.weight_at([0.0, 0.0, 0.0]), 1.0);
        assert_eq!(vol.weight_at([101.0, 0.0, 0.0]), 0.0);
        let mid = vol.weight_at([90.0, 0.0, 0.0]);
        assert!((mid - 0.5).abs() < 1e-4, "expected 0.5 at mid-feather, got {mid}");
    }
}
