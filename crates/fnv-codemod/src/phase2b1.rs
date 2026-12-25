//! Engine-independent API 0.2 Phase 2B.1 types, validation, and host bridge:
//! `hud-overlay` (`ui.overlay`) and `combat-pipeline` (`combat.write`).
//!
//! All guest inputs are validated before any registry mutation or engine
//! command is staged. Committed commands and scope events are delivered in
//! exact chronological order to [`Phase2b1Host`] on transaction commit, and
//! rolled back on trap or error.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::{
    validate_asset_path, validate_nonzero_vec3, validate_positive_max, validate_range,
    validate_vec3,
};
use crate::runtime::ScopeEvent;
use std::sync::{Arc, Mutex, PoisonError};

// ---------------------------------------------------------------------------
// Bounds & Quotas
// ---------------------------------------------------------------------------

pub const MAX_HUD_TEXT_BYTES: usize = 512;
pub const MAX_RADIAL_ID_BYTES: usize = 64;
pub const MAX_RADIAL_LABEL_BYTES: usize = 128;
pub const MIN_HUD_FONT_SIZE: f32 = 8.0;
pub const MAX_HUD_FONT_SIZE: f32 = 96.0;
pub const MAX_HUD_BORDER_WIDTH: f32 = 32.0;
pub const MAX_HUD_TTL_SECS: f32 = 3600.0;
pub const MAX_HUD_Z_ORDER: i32 = 10_000;
pub const MIN_HUD_Z_ORDER: i32 = -10_000;
pub const MIN_RADIAL_ENTRIES: usize = 2;
pub const MAX_RADIAL_ENTRIES: usize = 12;
pub const MAX_HUD_ELEMENTS_PER_MOD: usize = 128;

pub const MIN_DAMAGE_SCALE: f32 = 0.0;
pub const MAX_DAMAGE_SCALE: f32 = 10.0;
pub const MIN_DAMAGE_FLAT_DELTA: f32 = -10_000.0;
pub const MAX_DAMAGE_FLAT_DELTA: f32 = 10_000.0;
pub const MAX_DAMAGE_REFLECT: f32 = 10_000.0;

pub const MIN_PROJECTILE_SPEED: f32 = 1.0;
pub const MAX_PROJECTILE_SPEED: f32 = 20_000.0;
pub const MIN_PROJECTILE_GRAVITY: f32 = -5.0;
pub const MAX_PROJECTILE_GRAVITY: f32 = 5.0;
pub const MAX_HOMING_TURN_RATE: f32 = 20.0;
pub const MAX_PROJECTILE_BOUNCES: u8 = 16;
pub const MAX_PROJECTILE_DAMAGE: f32 = 10_000.0;
pub const MAX_PROJECTILE_IMPACT_RADIUS: f32 = 2_000.0;
pub const MIN_PROJECTILE_LIFETIME_SECS: f32 = 0.05;
pub const MAX_PROJECTILE_LIFETIME_SECS: f32 = 60.0;
pub const MAX_PROJECTILES_PER_MOD: usize = 64;

// ---------------------------------------------------------------------------
// Domain Types — `hud-overlay`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenPoint {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub on_screen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudRectSpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub fill: Rgba,
    pub border_width: f32,
    pub border_color: Rgba,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudBarSpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub value: f32,
    pub fill: Rgba,
    pub bg: Rgba,
    pub border_color: Rgba,
    pub label: Option<String>,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudTextSpec {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub font_size: f32,
    pub color: Rgba,
    pub align: TextAlign,
    pub shadow: bool,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HudIconSpec {
    pub asset: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub tint: Rgba,
    pub z_order: i32,
    pub ttl_secs: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadialEntry {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub color: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RadialMenuSpec {
    pub center_x: f32,
    pub center_y: f32,
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub entries: Vec<RadialEntry>,
    pub z_order: i32,
}

// ---------------------------------------------------------------------------
// Domain Types — `combat-pipeline`
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DamageKind {
    Ballistic,
    Melee,
    Explosion,
    Projectile,
    Fall,
    Trap,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreDamageEvent {
    pub attacker: Option<u32>,
    pub target: u32,
    pub base_damage: f32,
    pub weapon: Option<u32>,
    pub damage_kind: DamageKind,
    pub is_critical: bool,
    pub is_headshot: bool,
    pub hit_pos: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageDecision {
    pub scale: f32,
    pub flat_delta: f32,
    pub cancel: bool,
    pub reflect_to_attacker: f32,
}

impl Default for DamageDecision {
    fn default() -> Self {
        Self::PASS_THROUGH
    }
}

impl DamageDecision {
    pub const PASS_THROUGH: Self = Self {
        scale: 1.0,
        flat_delta: 0.0,
        cancel: false,
        reflect_to_attacker: 0.0,
    };

    /// Sanitize untrusted guest values into finite, clamped bounds.
    pub fn sanitized(self) -> Self {
        let scale = if self.scale.is_finite() {
            self.scale.clamp(MIN_DAMAGE_SCALE, MAX_DAMAGE_SCALE)
        } else {
            1.0
        };
        let flat_delta = if self.flat_delta.is_finite() {
            self.flat_delta
                .clamp(MIN_DAMAGE_FLAT_DELTA, MAX_DAMAGE_FLAT_DELTA)
        } else {
            0.0
        };
        let reflect_to_attacker = if self.reflect_to_attacker.is_finite() {
            self.reflect_to_attacker.clamp(0.0, MAX_DAMAGE_REFLECT)
        } else {
            0.0
        };
        Self {
            scale,
            flat_delta,
            cancel: self.cancel,
            reflect_to_attacker,
        }
    }
}

/// Deterministic folded outcome across all subscribed `on-pre-damage` mods.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldedDamageDecision {
    pub effective_damage: f32,
    pub cancelled: bool,
    pub reflect_to_attacker: f32,
}

/// Fold guest damage decisions in deterministic ascending mod load order.
pub fn fold_damage_decisions(
    base_damage: f32,
    decisions: impl IntoIterator<Item = DamageDecision>,
) -> FoldedDamageDecision {
    let mut effective = if base_damage.is_finite() {
        base_damage.max(0.0)
    } else {
        0.0
    };
    let mut cancelled = false;
    let mut total_reflect = 0.0f32;
    for raw in decisions {
        let d = raw.sanitized();
        if d.cancel {
            cancelled = true;
        }
        if !cancelled {
            effective = (effective * d.scale + d.flat_delta).max(0.0);
        }
        total_reflect = (total_reflect + d.reflect_to_attacker).clamp(0.0, MAX_DAMAGE_REFLECT);
    }
    if cancelled {
        effective = 0.0;
    }
    FoldedDamageDecision {
        effective_damage: effective,
        cancelled,
        reflect_to_attacker: total_reflect,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectileVisual {
    Form(u32),
    Asset(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectileSpec {
    pub visual: ProjectileVisual,
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub speed: f32,
    pub gravity_scale: f32,
    pub homing_target: Option<u32>,
    pub homing_turn_rate: f32,
    pub max_bounces: u8,
    pub damage: f32,
    pub shooter: Option<u32>,
    pub impact_radius: f32,
    pub impact_color: Rgba,
    pub lifetime_secs: f32,
}

// ---------------------------------------------------------------------------
// Validation Helpers
// ---------------------------------------------------------------------------

pub fn validate_rgba(c: Rgba, field: &str) -> Result<Rgba, String> {
    for (chan, val) in [("r", c.r), ("g", c.g), ("b", c.b), ("a", c.a)] {
        if !val.is_finite() || !(0.0..=1.0).contains(&val) {
            return Err(format!(
                "{field}.{chan} must be finite in [0.0, 1.0], got {val}"
            ));
        }
    }
    Ok(c)
}

fn validate_hud_coord(v: f32, field: &str) -> Result<f32, String> {
    validate_range(v, -0.5, 1.5, field)?;
    Ok(v)
}

fn validate_hud_size(v: f32, field: &str) -> Result<f32, String> {
    validate_positive_max(v, 2.0, field)?;
    Ok(v)
}

fn validate_hud_z(z: i32) -> Result<i32, String> {
    if !(MIN_HUD_Z_ORDER..=MAX_HUD_Z_ORDER).contains(&z) {
        return Err(format!(
            "z-order must be in [{MIN_HUD_Z_ORDER}, {MAX_HUD_Z_ORDER}], got {z}"
        ));
    }
    Ok(z)
}

fn validate_ttl(ttl: Option<f32>) -> Result<Option<f32>, String> {
    match ttl {
        None => Ok(None),
        Some(v) => {
            validate_positive_max(v, MAX_HUD_TTL_SECS, "ttl-secs")?;
            Ok(Some(v))
        }
    }
}

pub fn validate_hud_rect_spec(spec: &HudRectSpec) -> Result<HudRectSpec, String> {
    Ok(HudRectSpec {
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        w: validate_hud_size(spec.w, "w")?,
        h: validate_hud_size(spec.h, "h")?,
        fill: validate_rgba(spec.fill, "fill")?,
        border_width: {
            validate_range(spec.border_width, 0.0, MAX_HUD_BORDER_WIDTH, "border-width")?;
            spec.border_width
        },
        border_color: validate_rgba(spec.border_color, "border-color")?,
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_hud_bar_spec(spec: &HudBarSpec) -> Result<HudBarSpec, String> {
    validate_range(spec.value, 0.0, 1.0, "value")?;
    if let Some(ref label) = spec.label {
        if label.len() > MAX_HUD_TEXT_BYTES {
            return Err(format!(
                "label exceeds {MAX_HUD_TEXT_BYTES} bytes (got {})",
                label.len()
            ));
        }
    }
    Ok(HudBarSpec {
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        w: validate_hud_size(spec.w, "w")?,
        h: validate_hud_size(spec.h, "h")?,
        value: spec.value,
        fill: validate_rgba(spec.fill, "fill")?,
        bg: validate_rgba(spec.bg, "bg")?,
        border_color: validate_rgba(spec.border_color, "border-color")?,
        label: spec.label.clone(),
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_hud_text_spec(spec: &HudTextSpec) -> Result<HudTextSpec, String> {
    if spec.text.len() > MAX_HUD_TEXT_BYTES {
        return Err(format!(
            "text exceeds {MAX_HUD_TEXT_BYTES} bytes (got {})",
            spec.text.len()
        ));
    }
    validate_range(
        spec.font_size,
        MIN_HUD_FONT_SIZE,
        MAX_HUD_FONT_SIZE,
        "font-size",
    )?;
    Ok(HudTextSpec {
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        text: spec.text.clone(),
        font_size: spec.font_size,
        color: validate_rgba(spec.color, "color")?,
        align: spec.align,
        shadow: spec.shadow,
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_hud_icon_spec(spec: &HudIconSpec) -> Result<HudIconSpec, String> {
    validate_asset_path(&spec.asset, &[".png", ".dds"], false, "icon asset")?;
    Ok(HudIconSpec {
        asset: spec.asset.clone(),
        x: validate_hud_coord(spec.x, "x")?,
        y: validate_hud_coord(spec.y, "y")?,
        w: validate_hud_size(spec.w, "w")?,
        h: validate_hud_size(spec.h, "h")?,
        tint: validate_rgba(spec.tint, "tint")?,
        z_order: validate_hud_z(spec.z_order)?,
        ttl_secs: validate_ttl(spec.ttl_secs)?,
    })
}

pub fn validate_radial_menu_spec(spec: &RadialMenuSpec) -> Result<RadialMenuSpec, String> {
    validate_range(spec.center_x, 0.0, 1.0, "center-x")?;
    validate_range(spec.center_y, 0.0, 1.0, "center-y")?;
    validate_range(spec.inner_radius, 0.0, 0.45, "inner-radius")?;
    validate_range(spec.outer_radius, 0.02, 0.5, "outer-radius")?;
    if spec.inner_radius >= spec.outer_radius {
        return Err("inner-radius must be strictly less than outer-radius".into());
    }
    if !(MIN_RADIAL_ENTRIES..=MAX_RADIAL_ENTRIES).contains(&spec.entries.len()) {
        return Err(format!(
            "radial menu requires {MIN_RADIAL_ENTRIES}..={MAX_RADIAL_ENTRIES} entries (got {})",
            spec.entries.len()
        ));
    }
    let mut entries = Vec::with_capacity(spec.entries.len());
    for (idx, entry) in spec.entries.iter().enumerate() {
        if entry.id.is_empty() || entry.id.len() > MAX_RADIAL_ID_BYTES {
            return Err(format!(
                "entries[{idx}].id must be 1..={MAX_RADIAL_ID_BYTES} bytes"
            ));
        }
        if entry.label.is_empty() || entry.label.len() > MAX_RADIAL_LABEL_BYTES {
            return Err(format!(
                "entries[{idx}].label must be 1..={MAX_RADIAL_LABEL_BYTES} bytes"
            ));
        }
        if let Some(ref icon) = entry.icon {
            validate_asset_path(icon, &[".png", ".dds"], false, "radial entry icon")?;
        }
        entries.push(RadialEntry {
            id: entry.id.clone(),
            label: entry.label.clone(),
            icon: entry.icon.clone(),
            color: validate_rgba(entry.color, "entry.color")?,
        });
    }
    Ok(RadialMenuSpec {
        center_x: spec.center_x,
        center_y: spec.center_y,
        inner_radius: spec.inner_radius,
        outer_radius: spec.outer_radius,
        entries,
        z_order: validate_hud_z(spec.z_order)?,
    })
}

pub fn validate_projectile_spec(spec: &ProjectileSpec) -> Result<ProjectileSpec, String> {
    match &spec.visual {
        ProjectileVisual::Form(id) => {
            if *id == 0 {
                return Err("projectile visual form-id must be non-zero".into());
            }
        }
        ProjectileVisual::Asset(path) => {
            validate_asset_path(path, &[".glb", ".gltf", ".nif"], true, "projectile asset")?;
        }
    }
    validate_vec3(spec.origin, "origin")?;
    validate_nonzero_vec3(spec.direction, "direction")?;
    let len = (spec.direction[0] * spec.direction[0]
        + spec.direction[1] * spec.direction[1]
        + spec.direction[2] * spec.direction[2])
        .sqrt();
    let direction = [
        spec.direction[0] / len,
        spec.direction[1] / len,
        spec.direction[2] / len,
    ];
    validate_range(
        spec.speed,
        MIN_PROJECTILE_SPEED,
        MAX_PROJECTILE_SPEED,
        "speed",
    )?;
    validate_range(
        spec.gravity_scale,
        MIN_PROJECTILE_GRAVITY,
        MAX_PROJECTILE_GRAVITY,
        "gravity-scale",
    )?;
    validate_range(
        spec.homing_turn_rate,
        0.0,
        MAX_HOMING_TURN_RATE,
        "homing-turn-rate",
    )?;
    if spec.max_bounces > MAX_PROJECTILE_BOUNCES {
        return Err(format!(
            "max-bounces must be <= {MAX_PROJECTILE_BOUNCES}, got {}",
            spec.max_bounces
        ));
    }
    validate_range(spec.damage, 0.0, MAX_PROJECTILE_DAMAGE, "damage")?;
    validate_range(
        spec.impact_radius,
        0.0,
        MAX_PROJECTILE_IMPACT_RADIUS,
        "impact-radius",
    )?;
    let impact_color = validate_rgba(spec.impact_color, "impact-color")?;
    validate_range(
        spec.lifetime_secs,
        MIN_PROJECTILE_LIFETIME_SECS,
        MAX_PROJECTILE_LIFETIME_SECS,
        "lifetime-secs",
    )?;
    Ok(ProjectileSpec {
        visual: spec.visual.clone(),
        origin: spec.origin,
        direction,
        speed: spec.speed,
        gravity_scale: spec.gravity_scale,
        homing_target: spec.homing_target,
        homing_turn_rate: spec.homing_turn_rate,
        max_bounces: spec.max_bounces,
        damage: spec.damage,
        shooter: spec.shooter,
        impact_radius: spec.impact_radius,
        impact_color,
        lifetime_secs: spec.lifetime_secs,
    })
}

// ---------------------------------------------------------------------------
// Host Commands & Bridge Trait
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2b1Command {
    DrawStroke {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudRectSpec,
        radius: Option<f32>,
    },
    DrawRect {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudRectSpec,
    },
    UpdateRect {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudRectSpec,
    },
    DrawBar {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudBarSpec,
    },
    UpdateBar {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudBarSpec,
    },
    DrawText {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudTextSpec,
    },
    UpdateText {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudTextSpec,
    },
    DrawIcon {
        owner: OwnerScope,
        token: HandleToken,
        spec: HudIconSpec,
    },
    DrawRadialMenu {
        owner: OwnerScope,
        token: HandleToken,
        spec: RadialMenuSpec,
    },
    SpawnProjectile {
        owner: OwnerScope,
        token: HandleToken,
        spec: ProjectileSpec,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2b1Action {
    Command(Phase2b1Command),
    Scope(ScopeEvent),
}

/// Engine-supplied adapter for Phase 2B.1 (`hud-overlay` & `combat-pipeline`).
pub trait Phase2b1Host: Send + Sync {
    /// Project a game world position (Z-up) into normalized `0.0..=1.0` screen space.
    fn world_to_screen(&self, pos: [f32; 3]) -> Option<ScreenPoint>;

    /// Apply a committed Phase 2B.1 command or scope teardown event.
    fn apply_action(&self, action: Phase2b1Action);

    /// Drain handles whose lifetime expired or whose async load failed in the engine
    /// so [`OwnedHandleRegistry`] reclaims them.
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }

    /// Drain radial menu selections as `(owner_mod_id, handle_token, entry_id)`.
    fn drain_radial_events(&self) -> Vec<(String, u64, String)> {
        Vec::new()
    }
}

/// Recording test host for Phase 2B.1 unit and 2-way (Rust == Luau) parity tests.
#[derive(Clone, Default)]
pub struct RecordingPhase2b1Host {
    inner: Arc<Mutex<RecordingInner>>,
}

#[derive(Default)]
struct RecordingInner {
    actions: Vec<Phase2b1Action>,
    screen_point: Option<ScreenPoint>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    radial_events: Vec<(String, u64, String)>,
}

impl RecordingPhase2b1Host {
    pub fn set_screen_point(&self, point: Option<ScreenPoint>) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .screen_point = point;
    }

    pub fn push_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .finished_handles
            .push((owner, token));
    }

    pub fn push_radial_event(&self, owner_mod_id: String, handle: u64, entry_id: String) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .radial_events
            .push((owner_mod_id, handle, entry_id));
    }

    pub fn actions(&self) -> Vec<Phase2b1Action> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .clone()
    }

    pub fn commands(&self) -> Vec<Phase2b1Command> {
        self.actions()
            .into_iter()
            .filter_map(|a| match a {
                Phase2b1Action::Command(c) => Some(c),
                Phase2b1Action::Scope(_) => None,
            })
            .collect()
    }

    pub fn take_actions(&self) -> Vec<Phase2b1Action> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .actions,
        )
    }
}

impl Phase2b1Host for RecordingPhase2b1Host {
    fn world_to_screen(&self, pos: [f32; 3]) -> Option<ScreenPoint> {
        if !pos.iter().all(|v| v.is_finite()) {
            return None;
        }
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.screen_point.or(Some(ScreenPoint {
            x: 0.5,
            y: 0.5,
            depth: 100.0,
            on_screen: true,
        }))
    }

    fn apply_action(&self, action: Phase2b1Action) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .actions
            .push(action);
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished_handles,
        )
    }

    fn drain_radial_events(&self) -> Vec<(String, u64, String)> {
        std::mem::take(
            &mut self
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .radial_events,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_dot_asset_extensions() {
        let bad_icon = HudIconSpec {
            asset: "assets/icons/notpng".into(),
            x: 0.1,
            y: 0.1,
            w: 0.1,
            h: 0.1,
            tint: Rgba::WHITE,
            z_order: 0,
            ttl_secs: None,
        };
        assert!(validate_hud_icon_spec(&bad_icon).is_err());

        let good_icon = HudIconSpec {
            asset: "assets/icons/ok.png".into(),
            ..bad_icon
        };
        assert!(validate_hud_icon_spec(&good_icon).is_ok());

        let bad_radial = RadialMenuSpec {
            center_x: 0.5,
            center_y: 0.5,
            inner_radius: 0.05,
            outer_radius: 0.2,
            entries: vec![
                RadialEntry {
                    id: "a".into(),
                    label: "A".into(),
                    icon: Some("assets/icons/notdds".into()),
                    color: Rgba::WHITE,
                },
                RadialEntry {
                    id: "b".into(),
                    label: "B".into(),
                    icon: None,
                    color: Rgba::WHITE,
                },
            ],
            z_order: 0,
        };
        assert!(validate_radial_menu_spec(&bad_radial).is_err());

        let bad_proj = ProjectileSpec {
            visual: ProjectileVisual::Asset("assets/meshes/notglb".into()),
            origin: [0.0, 0.0, 0.0],
            direction: [0.0, 1.0, 0.0],
            speed: 100.0,
            gravity_scale: 0.0,
            homing_target: None,
            homing_turn_rate: 0.0,
            max_bounces: 0,
            damage: 10.0,
            shooter: None,
            impact_radius: 0.0,
            impact_color: Rgba::WHITE,
            lifetime_secs: 1.0,
        };
        assert!(validate_projectile_spec(&bad_proj).is_err());

        let good_proj = ProjectileSpec {
            visual: ProjectileVisual::Asset("assets/meshes/ok.glb".into()),
            ..bad_proj
        };
        assert!(validate_projectile_spec(&good_proj).is_ok());
    }
}
