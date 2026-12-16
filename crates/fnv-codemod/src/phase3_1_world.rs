//! Code-mod API 0.3.1 world, travel, environment, and background asset preparation
//! domain types, validation, and host-bridge traits.

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_vec3};

/// Explicit outdoor/indoor environment policy for Zero-ESP cells (`A4`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EnvironmentKind {
    #[default]
    Interior,
    Exterior,
    ShelteredExterior,
}

/// Environment policy specification (`world-builder-ext.set-cell-environment`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnvironmentSpec {
    pub kind: EnvironmentKind,
    pub climate: Option<u32>,
}

/// Asset kind for explicit `assets.preload` requests (`C1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetKind {
    StaticGltf,
    SkinnedGltf,
    PcmVoice,
    Lip,
}

/// Stable terminal failure reason shared across asset preparation and staged travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FailureReason {
    InvalidAsset,
    UnsupportedFormat,
    Budget,
    Timeout,
    NoSupport,
    NoPath,
    Retired,
    Internal,
}

/// Request payload for `assets.preload`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetRequest {
    pub path: String,
    pub kind: AssetKind,
}

/// State of a background asset preparation ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetState {
    Queued,
    Preparing,
    Uploading,
    Ready,
    Cancelled,
    Failed(FailureReason),
}

/// Owner-scoped asset budget snapshot (`assets.budget-snapshot`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssetBudgetSnapshot {
    pub cpu_staging_bytes: u64,
    pub gpu_resident_bytes: u64,
    pub cpu_staging_cap_bytes: u64,
    pub gpu_resident_cap_bytes: u64,
    pub pending_jobs: u32,
    pub pending_job_cap: u32,
    pub cache_hits: u64,
    pub budget_denials: u64,
}

/// Committed arrival outcome for `world-builder-ext.request-travel`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrival {
    pub cell: HandleToken,
    pub feet: [f32; 3],
    pub heading_deg: f32,
}

/// State of a staged travel request (`A3` / `C1`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TravelState {
    Pending,
    Committed(Arrival),
    Cancelled,
    Superseded,
    Failed(FailureReason),
}

/// Subscription bitflags for `events-v031`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ExtensionEventKind {
    TravelFinished = 1 << 0,
    AssetFinished = 1 << 1,
    InteractableActivated = 1 << 2,
}

impl ExtensionEventKind {
    pub const fn bit(self) -> u32 {
        self as u32
    }
}

/// Owner-addressed API 0.3.1 extension event (`on-event-v031`).
#[derive(Clone, Debug, PartialEq)]
pub enum ExtensionEvent {
    InteractableActivated {
        owner_mod_id: String,
        handle: u32,
        key: String,
        position: [f32; 3],
    },
    TravelFinished {
        owner_mod_id: String,
        ticket: u64,
        state: TravelState,
    },
    AssetFinished {
        owner_mod_id: String,
        ticket: u64,
        state: AssetState,
    },
}

impl ExtensionEvent {
    pub const fn kind(&self) -> ExtensionEventKind {
        match self {
            Self::InteractableActivated { .. } => ExtensionEventKind::InteractableActivated,
            Self::TravelFinished { .. } => ExtensionEventKind::TravelFinished,
            Self::AssetFinished { .. } => ExtensionEventKind::AssetFinished,
        }
    }

    pub fn owner_mod_id(&self) -> &str {
        match self {
            Self::InteractableActivated { owner_mod_id, .. }
            | Self::TravelFinished { owner_mod_id, .. }
            | Self::AssetFinished { owner_mod_id, .. } => owner_mod_id,
        }
    }
}

/// Maximum pending + retained terminal asset tickets per owner (`C1` / budget policy).
pub const MAX_PENDING_ASSET_JOBS_PER_OWNER: u32 = 32;
/// Maximum pending + retained terminal asset tickets globally.
pub const MAX_PENDING_ASSET_JOBS_GLOBAL: u32 = 128;

/// Validate an `assets.preload` request path against its declared [`AssetKind`].
pub fn validate_asset_request(req: &AssetRequest) -> Result<(), String> {
    let allowed: &[&str] = match req.kind {
        AssetKind::StaticGltf | AssetKind::SkinnedGltf => &[".glb", ".gltf"],
        AssetKind::PcmVoice => &[".wav", ".ogg"],
        AssetKind::Lip => &[".lip"],
    };
    validate_asset_path(&req.path, allowed, false, "asset-request.path")
}

/// Validate optional travel destination override coordinates and heading.
pub fn validate_travel_request(
    feet: Option<[f32; 3]>,
    heading_deg: Option<f32>,
) -> Result<(), String> {
    if let Some(pos) = feet {
        validate_vec3(pos, "feet")?;
    }
    if let Some(yaw) = heading_deg {
        if !yaw.is_finite() {
            return Err("heading-deg must be finite".into());
        }
    }
    Ok(())
}

/// Engine bridge trait for `assets@0.3.1`, implemented in `nvf-play` / `nvforever`.
pub trait Phase3_1AssetsHost: Send + Sync {
    fn preload(&self, _owner: &OwnerScope, _request: AssetRequest) -> Result<u64, String> {
        Err("background asset preparation host is unavailable".into())
    }

    fn get_status(&self, _owner: &OwnerScope, _ticket: u64) -> Result<AssetState, String> {
        Err("asset ticket not found".into())
    }

    fn cancel(&self, _owner: &OwnerScope, _ticket: u64) -> Result<bool, String> {
        Ok(false)
    }

    fn release(&self, _owner: &OwnerScope, _ticket: u64) -> Result<(), String> {
        Err("asset ticket not found".into())
    }

    fn budget_snapshot(&self, _owner: &OwnerScope) -> AssetBudgetSnapshot {
        AssetBudgetSnapshot::default()
    }

    fn retire_owner(&self, _owner: &OwnerScope) {}

    fn drain_events(&self) -> Vec<ExtensionEvent> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_asset_requests_and_travel_args() {
        assert!(validate_asset_request(&AssetRequest {
            path: "assets/house.glb".into(),
            kind: AssetKind::StaticGltf,
        })
        .is_ok());
        assert!(validate_asset_request(&AssetRequest {
            path: "assets/../evil.glb".into(),
            kind: AssetKind::StaticGltf,
        })
        .is_err());
        assert!(validate_asset_request(&AssetRequest {
            path: "assets/voice.wav".into(),
            kind: AssetKind::StaticGltf,
        })
        .is_err());
        assert!(validate_asset_request(&AssetRequest {
            path: "assets/voice.ogg".into(),
            kind: AssetKind::PcmVoice,
        })
        .is_ok());
        assert!(validate_asset_request(&AssetRequest {
            path: "assets/voice.lip".into(),
            kind: AssetKind::Lip,
        })
        .is_ok());

        assert!(validate_travel_request(Some([0.0, 10.0, 20.0]), Some(90.0)).is_ok());
        assert!(validate_travel_request(Some([f32::NAN, 0.0, 0.0]), None).is_err());
        assert!(validate_travel_request(None, Some(f32::INFINITY)).is_err());
    }
}
