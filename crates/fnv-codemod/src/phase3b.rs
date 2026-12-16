//! Code-mod API 0.3 Pillar 2 (Phase 3B) domain types, validation, budgets,
//! and host-bridge traits: World Builder (`world-builder` / `world.build`) —
//! Zero-ESP Interior Cells, `[E]` Door Portals, Runtime Local Navmesh Baking,
//! and Scoped Layered Terrain Sculpting.

use crate::modifiers::{LayerName, OwnerScope};
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_vec3};
use crate::phase2b1::Rgba;
use crate::ScopeEvent;

/// Collision-free synthetic interior cell FormID window (`0xFE7F_B000..0xFE7F_C000`).
pub const CODEMOD_INTERIOR_CELL_FORM_BASE: u32 = 0xFE7F_B000;
pub const CODEMOD_INTERIOR_CELL_FORM_END: u32 = 0xFE7F_C000;

/// Collision-free synthetic door portal FormID window (`0xFE7F_C000..0xFE7F_D000`).
pub const CODEMOD_DOOR_PORTAL_FORM_BASE: u32 = 0xFE7F_C000;
pub const CODEMOD_DOOR_PORTAL_FORM_END: u32 = 0xFE7F_D000;

/// Collision-free synthetic runtime navmesh region FormID window (`0xFE7F_D000..0xFE7F_E000`).
pub const CODEMOD_NAVMESH_REGION_FORM_BASE: u32 = 0xFE7F_D000;
pub const CODEMOD_NAVMESH_REGION_FORM_END: u32 = 0xFE7F_E000;

/// Collision-free synthetic terrain sculpt static collider FormID window (`0xFE7F_E000..0xFE7F_F000`).
pub const CODEMOD_SCULPT_COLLIDER_FORM_BASE: u32 = 0xFE7F_E000;
pub const CODEMOD_SCULPT_COLLIDER_FORM_END: u32 = 0xFE7F_F000;

// Compile-time disjointness assertions covering ALL Code Mods 0.2 & 0.3 FormID windows.
const _: () = {
    use crate::phase2c::{CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END};
    use crate::phase2c1::{
        CODEMOD_MARKER_FORM_BASE, CODEMOD_MARKER_FORM_END, CODEMOD_NOTE_FORM_BASE,
        CODEMOD_NOTE_FORM_END, CODEMOD_QUEST_FORM_BASE, CODEMOD_QUEST_FORM_END,
        CODEMOD_RECIPE_FORM_BASE, CODEMOD_RECIPE_FORM_END,
    };
    use crate::phase2d::{CODEMOD_VEHICLE_TRUNK_FORM_BASE, CODEMOD_VEHICLE_TRUNK_FORM_END};

    const LAMBDA_BASE: u32 = 0xFE80_0000;
    assert!(CODEMOD_QUEST_FORM_BASE < CODEMOD_QUEST_FORM_END);
    assert!(CODEMOD_QUEST_FORM_END <= CODEMOD_MARKER_FORM_BASE);
    assert!(CODEMOD_MARKER_FORM_BASE < CODEMOD_MARKER_FORM_END);
    assert!(CODEMOD_MARKER_FORM_END <= CODEMOD_NOTE_FORM_BASE);
    assert!(CODEMOD_NOTE_FORM_BASE < CODEMOD_NOTE_FORM_END);
    assert!(CODEMOD_NOTE_FORM_END <= CODEMOD_RECIPE_FORM_BASE);
    assert!(CODEMOD_RECIPE_FORM_BASE < CODEMOD_RECIPE_FORM_END);
    assert!(CODEMOD_RECIPE_FORM_END <= CODEMOD_VEHICLE_TRUNK_FORM_BASE);
    assert!(CODEMOD_VEHICLE_TRUNK_FORM_BASE < CODEMOD_VEHICLE_TRUNK_FORM_END);
    assert!(CODEMOD_VEHICLE_TRUNK_FORM_END <= CODEMOD_RUNTIME_FORM_BASE);
    assert!(CODEMOD_RUNTIME_FORM_BASE < CODEMOD_RUNTIME_FORM_END);
    assert!(CODEMOD_RUNTIME_FORM_END <= CODEMOD_INTERIOR_CELL_FORM_BASE);
    assert!(CODEMOD_INTERIOR_CELL_FORM_BASE < CODEMOD_INTERIOR_CELL_FORM_END);
    assert!(CODEMOD_INTERIOR_CELL_FORM_END <= CODEMOD_DOOR_PORTAL_FORM_BASE);
    assert!(CODEMOD_DOOR_PORTAL_FORM_BASE < CODEMOD_DOOR_PORTAL_FORM_END);
    assert!(CODEMOD_DOOR_PORTAL_FORM_END <= CODEMOD_NAVMESH_REGION_FORM_BASE);
    assert!(CODEMOD_NAVMESH_REGION_FORM_BASE < CODEMOD_NAVMESH_REGION_FORM_END);
    assert!(CODEMOD_NAVMESH_REGION_FORM_END <= CODEMOD_SCULPT_COLLIDER_FORM_BASE);
    assert!(CODEMOD_SCULPT_COLLIDER_FORM_BASE < CODEMOD_SCULPT_COLLIDER_FORM_END);
    assert!(CODEMOD_SCULPT_COLLIDER_FORM_END <= LAMBDA_BASE);
};

/// Hard per-mod quotas.
pub const MAX_INTERIOR_CELLS_PER_MOD: usize = 16;
pub const MAX_DOOR_PORTALS_PER_MOD: usize = 64;
pub const MAX_NAVMESH_REGIONS_PER_MOD: usize = 16;
pub const MAX_NAVMESH_QUADS_PER_REGION: usize = 2048;
pub const MAX_NAVMESH_TRIS_PER_REGION: usize = 4096;
pub const MAX_TERRAIN_SCULPT_LAYERS_PER_MOD: usize = 32;

/// Key and display text limits.
pub const MAX_WORLD_KEY_BYTES: usize = 64;
pub const MAX_WORLD_TEXT_BYTES: usize = 128;

/// Allowed extensions for `.glb`/`.gltf` shells and door visuals (leading dots required).
pub const ALLOWED_MESH_EXTENSIONS: &[&str] = &[".glb", ".gltf"];
/// Allowed extensions for interior ambient audio (leading dots required).
pub const ALLOWED_AUDIO_EXTENSIONS: &[&str] = &[".wav", ".ogg"];

/// Spawn point inside a Zero-ESP interior cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnPoint {
    pub pos: [f32; 3],
    pub yaw: f32,
}

/// Definition of a Zero-ESP interior cell (`define-interior-cell`).
#[derive(Clone, Debug, PartialEq)]
pub struct InteriorCellSpec {
    pub cell_key: String,
    pub name: String,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub ambient_color: Rgba,
    pub ambient_intensity: f32,
    pub fog_color: Rgba,
    pub fog_near: f32,
    pub fog_far: f32,
    pub ambient_audio: Option<String>,
    pub default_spawn: SpawnPoint,
    pub shell_asset: Option<String>,
    pub allow_fast_travel: bool,
}

/// Definition of an `[E]` door portal (`register-door-portal`).
#[derive(Clone, Debug, PartialEq)]
pub struct DoorPortalSpec {
    pub portal_key: String,
    pub src_cell: Option<String>,
    pub src_pos: [f32; 3],
    pub src_radius: f32,
    pub src_ref: Option<u32>,
    pub dst_cell: Option<String>,
    pub dst_pos: [f32; 3],
    pub dst_yaw: f32,
    pub prompt_text: String,
    pub visual_asset: Option<String>,
}

/// Walkable quad (split into two triangles `(p0, p1, p2)` and `(p0, p2, p3)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavmeshQuad {
    pub p0: [f32; 3],
    pub p1: [f32; 3],
    pub p2: [f32; 3],
    pub p3: [f32; 3],
}

/// Runtime local navmesh bake region (`bake-navmesh-region`).
#[derive(Clone, Debug, PartialEq)]
pub struct NavmeshRegionSpec {
    pub region_key: String,
    pub cell: Option<String>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub surfaces: Vec<NavmeshQuad>,
}

/// Terrain sculpt brush kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerrainBrushKind {
    Raise,
    Lower,
    Flatten,
    Smooth,
}

impl TerrainBrushKind {
    pub const ALL: [Self; 4] = [Self::Raise, Self::Lower, Self::Flatten, Self::Smooth];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::Flatten => "flatten",
            Self::Smooth => "smooth",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// Scoped layered terrain sculpt patch (`set-terrain-sculpt-layer`).
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainSculptSpec {
    pub brush: TerrainBrushKind,
    pub center: [f32; 3],
    pub radius: f32,
    pub delta_height: f32,
    pub falloff: f32,
    pub splat_color: Option<Rgba>,
}

/// Commands emitted by `world-builder` host calls, committed transactionally with `ScopeState`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3bCommand {
    DefineInteriorCell {
        token: HandleToken,
        spec: InteriorCellSpec,
    },
    RegisterDoorPortal {
        token: HandleToken,
        spec: DoorPortalSpec,
    },
    TeleportToInterior {
        cell_key: String,
        pos: Option<[f32; 3]>,
        yaw: Option<f32>,
    },
    ExitInterior,
    BakeNavmeshRegion {
        token: HandleToken,
        spec: NavmeshRegionSpec,
    },
    ClearNavmeshRegion {
        token: HandleToken,
    },
    SetTerrainSculptLayer {
        layer: LayerName,
        spec: TerrainSculptSpec,
    },
    ClearTerrainSculptLayer {
        layer: LayerName,
    },
}

/// Committed actions delivered to [`Phase3bHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3bAction {
    Command {
        owner: OwnerScope,
        command: Phase3bCommand,
    },
    Scope(ScopeEvent),
}

#[derive(Clone, Debug)]
pub struct Interaction {
    pub key: String,
    pub label: String,
    pub action: String,
    pub world: u32,
    pub interior: Option<u32>,
    pub rig: Option<HandleToken>,
    pub position: [f32; 3],
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionState {
    Moving,
    Arrived,
    Cancelled,
    Blocked,
    NoSupport,
}

#[derive(Clone, Debug)]
pub struct FacialVoice {
    pub audio: String,
    pub lip: Option<String>,
    pub jaw: Option<String>,
    pub channels: Vec<(String, String)>,
    pub fade_ms: u32,
}

/// Engine bridge trait implemented by `nvf_play::codemod_p3b::Phase3bBridge`.
pub trait Phase3bHost: Send + Sync {
    fn apply_actions(&self, actions: &[Phase3bAction]);
    fn register_interactable(
        &self,
        _owner: &OwnerScope,
        _spec: Interaction,
    ) -> Result<u32, String> {
        Err("interactions unavailable".into())
    }
    fn unregister_interactable(&self, _owner: &OwnerScope, _id: u32) -> bool {
        false
    }
    /// A validated transform supersedes only motions already issued by this owner.
    fn direct_transform(&self, _owner: &OwnerScope, _rig: HandleToken) {}
    fn move_rig_to(
        &self,
        _owner: &OwnerScope,
        _rig: HandleToken,
        _destination: [f32; 3],
        _speed: f32,
        _ground: bool,
    ) -> Result<u32, String> {
        Err("motion unavailable".into())
    }
    fn motion(&self, _owner: &OwnerScope, _id: u32, _cancel: bool) -> Result<MotionState, String> {
        Err("motion unavailable".into())
    }
    fn morph(
        &self,
        _owner: &OwnerScope,
        _rig: HandleToken,
        _name: String,
        _weight: Option<f32>,
    ) -> Result<(), String> {
        Err("morphs unavailable".into())
    }
    fn prepare_voice(
        &self,
        _owner: &OwnerScope,
        _rig: HandleToken,
        _spec: &FacialVoice,
    ) -> Result<(), String> {
        Err("facial voice unavailable".into())
    }
    fn bind_voice(
        &self,
        _owner: &OwnerScope,
        _rig: HandleToken,
        _sound: HandleToken,
        _spec: FacialVoice,
    ) -> Result<(), String> {
        Err("facial voice unavailable".into())
    }

    /// Whether a committed interior cell with `(mod_id, cell_key)` currently exists.
    fn has_interior_cell(&self, _mod_id: &str, _cell_key: &str) -> bool {
        false
    }

    /// Whether a committed door portal with `(mod_id, portal_key)` currently exists.
    fn has_door_portal(&self, _mod_id: &str, _portal_key: &str) -> bool {
        false
    }

    /// Whether a committed navmesh region with `(mod_id, region_key)` currently exists.
    fn has_navmesh_region(&self, _mod_id: &str, _region_key: &str) -> bool {
        false
    }

    /// Number of committed terrain sculpt layers owned by `mod_id`.
    fn committed_sculpt_layer_count(&self, _mod_id: &str) -> usize {
        0
    }

    /// Whether a committed terrain sculpt layer `(mod_id, layer)` exists.
    fn has_sculpt_layer(&self, _mod_id: &str, _layer: &str) -> bool {
        false
    }

    /// Drain handles that the engine finished asynchronously so `ScopeState` can
    /// reclaim their quota slots.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }

    /// Set explicit environment/sky policy for an owned Zero-ESP cell (`0.3.1` A4).
    fn set_cell_environment(
        &self,
        _owner: &OwnerScope,
        _cell_token: HandleToken,
        _spec: crate::phase3_1_world::EnvironmentSpec,
    ) -> Result<(), String> {
        Err("world-builder-ext host is unavailable".into())
    }

    /// Queue a staged travel request (`0.3.1` A3 / C1) returning a monotonic ticket token.
    fn request_travel(
        &self,
        _owner: &OwnerScope,
        _cell_token: HandleToken,
        _feet: Option<[f32; 3]>,
        _heading_deg: Option<f32>,
    ) -> Result<u64, String> {
        Err("world-builder-ext host is unavailable".into())
    }

    /// Query the current state of an owned travel ticket.
    fn travel_status(
        &self,
        _owner: &OwnerScope,
        _ticket: u64,
    ) -> Result<crate::phase3_1_world::TravelState, String> {
        Err("travel ticket not found".into())
    }

    /// Cancel a pending travel ticket (`true` if cancelled while still pending).
    fn cancel_travel(&self, _owner: &OwnerScope, _ticket: u64) -> Result<bool, String> {
        Ok(false)
    }

    /// Explicitly release a terminal travel ticket early.
    fn release_travel(&self, _owner: &OwnerScope, _ticket: u64) -> Result<(), String> {
        Err("travel ticket not found".into())
    }

    /// Drain committed `0.3.1` travel extension events (`TravelFinished`).
    fn drain_v031_events(&self) -> Vec<crate::phase3_1_world::ExtensionEvent> {
        Vec::new()
    }
}

/// Validate a non-empty printable non-whitespace ASCII identifier (`1..=64` bytes).
pub fn validate_world_key(field: &str, key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_WORLD_KEY_BYTES {
        return Err(format!(
            "{field} must be 1..={MAX_WORLD_KEY_BYTES} ASCII bytes"
        ));
    }
    if !key
        .bytes()
        .all(|b| (0x21..=0x7E).contains(&b))
    {
        return Err(format!(
            "{field} must contain only printable non-whitespace ASCII"
        ));
    }
    Ok(())
}

/// Validate display text (`name`, `prompt-text`), rejecting empty/oversized/control chars.
pub fn validate_world_text(field: &str, text: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || text.len() > MAX_WORLD_TEXT_BYTES {
        return Err(format!(
            "{field} must be 1..={MAX_WORLD_TEXT_BYTES} UTF-8 bytes"
        ));
    }
    if text.chars().any(|c| c.is_control()) {
        return Err(format!("{field} must not contain control characters"));
    }
    Ok(())
}

fn validate_rgba(field: &str, c: Rgba) -> Result<Rgba, String> {
    if !c.r.is_finite() || !c.g.is_finite() || !c.b.is_finite() || !c.a.is_finite() {
        return Err(format!("{field} components must be finite"));
    }
    Ok(Rgba {
        r: c.r.clamp(0.0, 1.0),
        g: c.g.clamp(0.0, 1.0),
        b: c.b.clamp(0.0, 1.0),
        a: c.a.clamp(0.0, 1.0),
    })
}

fn validate_bounds(min: [f32; 3], max: [f32; 3]) -> Result<(), String> {
    validate_vec3(min, "bounds-min")?;
    validate_vec3(max, "bounds-max")?;
    if min[0] > max[0] || min[1] > max[1] || min[2] > max[2] {
        return Err("bounds-min must be <= bounds-max on every axis".to_string());
    }
    Ok(())
}

/// Validate and normalize an [`InteriorCellSpec`].
pub fn validate_interior_cell_spec(spec: &InteriorCellSpec) -> Result<InteriorCellSpec, String> {
    validate_world_key("cell-key", &spec.cell_key)?;
    validate_world_text("name", &spec.name)?;
    validate_bounds(spec.bounds_min, spec.bounds_max)?;
    let ambient_color = validate_rgba("ambient-color", spec.ambient_color)?;
    if !spec.ambient_intensity.is_finite() {
        return Err("ambient-intensity must be finite".to_string());
    }
    let ambient_intensity = spec.ambient_intensity.clamp(0.0, 8.0);
    let fog_color = validate_rgba("fog-color", spec.fog_color)?;
    if !spec.fog_near.is_finite() || !spec.fog_far.is_finite() {
        return Err("fog-near and fog-far must be finite".to_string());
    }
    let fog_near = spec.fog_near.max(0.0);
    let fog_far = spec.fog_far.max(fog_near);
    if let Some(ref audio) = spec.ambient_audio {
        validate_asset_path(audio, ALLOWED_AUDIO_EXTENSIONS, false, "ambient-audio")?;
    }
    validate_vec3(spec.default_spawn.pos, "default-spawn.pos")?;
    if !spec.default_spawn.yaw.is_finite() {
        return Err("default-spawn.yaw must be finite".to_string());
    }
    if let Some(ref shell) = spec.shell_asset {
        validate_asset_path(shell, ALLOWED_MESH_EXTENSIONS, false, "shell-asset")?;
    }
    Ok(InteriorCellSpec {
        cell_key: spec.cell_key.clone(),
        name: spec.name.clone(),
        bounds_min: spec.bounds_min,
        bounds_max: spec.bounds_max,
        ambient_color,
        ambient_intensity,
        fog_color,
        fog_near,
        fog_far,
        ambient_audio: spec.ambient_audio.clone(),
        default_spawn: spec.default_spawn,
        shell_asset: spec.shell_asset.clone(),
        allow_fast_travel: spec.allow_fast_travel,
    })
}

/// Validate and normalize a [`DoorPortalSpec`].
pub fn validate_door_portal_spec(spec: &DoorPortalSpec) -> Result<DoorPortalSpec, String> {
    validate_world_key("portal-key", &spec.portal_key)?;
    if let Some(ref src) = spec.src_cell {
        validate_world_key("src-cell", src)?;
    }
    validate_vec3(spec.src_pos, "src-pos")?;
    if !spec.src_radius.is_finite() || spec.src_radius <= 0.0 {
        return Err("src-radius must be finite and > 0".to_string());
    }
    let src_radius = spec.src_radius.clamp(16.0, 512.0);
    if let Some(ref dst) = spec.dst_cell {
        validate_world_key("dst-cell", dst)?;
    }
    validate_vec3(spec.dst_pos, "dst-pos")?;
    if !spec.dst_yaw.is_finite() {
        return Err("dst-yaw must be finite".to_string());
    }
    validate_world_text("prompt-text", &spec.prompt_text)?;
    if let Some(ref visual) = spec.visual_asset {
        validate_asset_path(visual, ALLOWED_MESH_EXTENSIONS, false, "visual-asset")?;
    }
    Ok(DoorPortalSpec {
        portal_key: spec.portal_key.clone(),
        src_cell: spec.src_cell.clone(),
        src_pos: spec.src_pos,
        src_radius,
        src_ref: spec.src_ref,
        dst_cell: spec.dst_cell.clone(),
        dst_pos: spec.dst_pos,
        dst_yaw: spec.dst_yaw,
        prompt_text: spec.prompt_text.clone(),
        visual_asset: spec.visual_asset.clone(),
    })
}

/// Validate a [`NavmeshRegionSpec`].
pub fn validate_navmesh_region_spec(spec: &NavmeshRegionSpec) -> Result<NavmeshRegionSpec, String> {
    validate_world_key("region-key", &spec.region_key)?;
    if let Some(ref cell) = spec.cell {
        validate_world_key("cell", cell)?;
    }
    validate_bounds(spec.bounds_min, spec.bounds_max)?;
    if spec.surfaces.len() > MAX_NAVMESH_QUADS_PER_REGION {
        return Err(format!(
            "surfaces exceeds maximum of {MAX_NAVMESH_QUADS_PER_REGION} quads ({MAX_NAVMESH_TRIS_PER_REGION} triangles)"
        ));
    }
    for (idx, q) in spec.surfaces.iter().enumerate() {
        validate_vec3(q.p0, &format!("surfaces[{idx}].p0"))?;
        validate_vec3(q.p1, &format!("surfaces[{idx}].p1"))?;
        validate_vec3(q.p2, &format!("surfaces[{idx}].p2"))?;
        validate_vec3(q.p3, &format!("surfaces[{idx}].p3"))?;
    }
    Ok(spec.clone())
}

/// Validate and normalize a [`TerrainSculptSpec`].
pub fn validate_terrain_sculpt_spec(spec: &TerrainSculptSpec) -> Result<TerrainSculptSpec, String> {
    validate_vec3(spec.center, "center")?;
    if !spec.radius.is_finite() {
        return Err("radius must be finite".to_string());
    }
    let radius = spec.radius.clamp(16.0, 2048.0);
    if !spec.delta_height.is_finite() {
        return Err("delta-height must be finite".to_string());
    }
    let delta_height = spec.delta_height.clamp(-512.0, 512.0);
    if !spec.falloff.is_finite() {
        return Err("falloff must be finite".to_string());
    }
    let falloff = spec.falloff.clamp(0.0, 1.0);
    let splat_color = match spec.splat_color {
        Some(c) => Some(validate_rgba("splat-color", c)?),
        None => None,
    };
    Ok(TerrainSculptSpec {
        brush: spec.brush,
        center: spec.center,
        radius,
        delta_height,
        falloff,
        splat_color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_interior_cell_and_asset_leading_dots() {
        let mut spec = InteriorCellSpec {
            cell_key: "bunker_01".into(),
            name: "Goodsprings Vault Bunker".into(),
            bounds_min: [-512.0, -512.0, -128.0],
            bounds_max: [512.0, 512.0, 384.0],
            ambient_color: Rgba { r: 0.2, g: 0.3, b: 0.4, a: 1.0 },
            ambient_intensity: 1.5,
            fog_color: Rgba { r: 0.05, g: 0.08, b: 0.1, a: 1.0 },
            fog_near: 128.0,
            fog_far: 1024.0,
            ambient_audio: Some("assets/bunker_hum.ogg".into()),
            default_spawn: SpawnPoint { pos: [0.0, 0.0, 4.0], yaw: 0.0 },
            shell_asset: Some("assets/bunker_room.glb".into()),
            allow_fast_travel: false,
        };
        let ok = validate_interior_cell_spec(&spec).expect("valid interior cell");
        assert_eq!(ok.cell_key, "bunker_01");

        // Reject traversal / wrong extension.
        spec.shell_asset = Some("assets/../evil.glb".into());
        assert!(validate_interior_cell_spec(&spec).is_err());
        spec.shell_asset = Some("assets/bunker.obj".into());
        assert!(validate_interior_cell_spec(&spec).is_err());
        spec.shell_asset = Some("assets/bunker_room.glb".into());
        spec.ambient_audio = Some("assets/bunker_hum.mp3".into());
        assert!(validate_interior_cell_spec(&spec).is_err());
    }

    #[test]
    fn clamps_terrain_sculpt_ranges_and_rejects_nan() {
        let spec = TerrainSculptSpec {
            brush: TerrainBrushKind::Flatten,
            center: [100.0, 200.0, 50.0],
            radius: 99999.0,
            delta_height: -9999.0,
            falloff: 2.5,
            splat_color: Some(Rgba { r: 1.5, g: 0.5, b: -0.2, a: 1.0 }),
        };
        let clamped = validate_terrain_sculpt_spec(&spec).expect("clamped");
        assert_eq!(clamped.radius, 2048.0);
        assert_eq!(clamped.delta_height, -512.0);
        assert_eq!(clamped.falloff, 1.0);
        assert_eq!(clamped.splat_color.unwrap().r, 1.0);
        assert_eq!(clamped.splat_color.unwrap().b, 0.0);

        let bad = TerrainSculptSpec { radius: f32::NAN, ..spec };
        assert!(validate_terrain_sculpt_spec(&bad).is_err());
    }
}
