//! What `nvse_jg10` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use fnv_sim::FormId;
use std::collections::HashMap;

/// PathToPoint's or PathToRef's request: the actor walks there without its package
/// changing [documented].
#[derive(Debug, Clone, PartialEq)]
pub struct PathRequest {
    pub actor: FormId,
    /// The point (PathToPoint) or the reference (PathToRef).
    pub to: PathTarget,
    /// TargetRadius: how near is there; 0 when not given.
    pub radius: f32,
    /// PathToPoint's TargetAngle (degrees) or PathToRef's FaceTarget (1: face it).
    pub angle: Option<f32>,
    pub face: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathTarget {
    Point([f32; 3]),
    Ref(FormId),
}

/// EjectCasing's request: a casing from the reference's weapon, from a node (else
/// ShellCasingNode) and of a model (else the weapon's) [documented].
#[derive(Debug, Clone, PartialEq)]
pub struct CasingRequest {
    pub actor: FormId,
    pub node: Option<String>,
    pub model: Option<String>,
}

/// TriggerScreenSplatterEx's textures and fade, for the engine's splats [documented].
#[derive(Debug, Clone, PartialEq)]
pub struct SplatterTextures {
    pub alpha: String,
    pub color: String,
    pub flare: String,
    pub fade: bool,
}

/// The session's state of this batch (none of it is saved: DisableMuzzleFlashLights
/// "does not persist through saves", HighlightBodyPartAlt is "session-persistent"
/// [documented]; the rest is a session's too [hypothesis]).
#[derive(Debug, Default)]
pub struct Jg10State {
    /// References scripts added to the navmesh obstacles, and those they took off.
    pub nav_obstacles: BTreeSet<FormId>,
    /// PathToPoint and PathToRef requests the engine has not taken.
    pub paths: Vec<PathRequest>,
    /// Poisons put on weapons: by (container, weapon), the container an actor (its
    /// equipped weapon) or the inventory reference's; with the hits each has left
    /// (`Game::take_hit_poison`).
    pub poisons: HashMap<(FormId, FormId), crate::weapon_poison::WeaponPoison>,
    /// EjectCasing requests the engine has not taken.
    pub casings: Vec<CasingRequest>,
    /// DisableMuzzleFlashLights' mode: 0 lights on, 1 off for all, 2 the player's off,
    /// 3 NPCs' off [documented].
    pub muzzle_lights_off: u8,
    /// SetWeaponScopeUIModel's picture (`None`: the weapon's own).
    pub scope_model: Option<String>,
    /// ToggleWeaponScopeUIModel's last call (`None`: never called).
    pub scope_visible: Option<bool>,
    /// The body part highlighted: the actor and the part (-1: everything but the weapon).
    pub highlight: Option<(FormId, i64)>,
    /// RemapLand's swaps: the target LAND takes the source worldspace's cell (x, y).
    pub land_remaps: BTreeMap<FormId, (FormId, i32, i32)>,
    /// ShowBarberMenuEx's flag and list, for the barber menu it opened.
    pub barber_filter: Option<(u8, FormId)>,
    /// TriggerScreenSplatterEx's textures for the splats of its call.
    pub splatter_textures: Option<SplatterTextures>,
    /// UpdateCrosshairPrompt and UpdateRepairMenu calls so far.
    pub prompt_refreshes: u64,
    pub repair_refreshes: u64,
    /// The last land texture found under each reference, kept for where none lies under
    /// it (GetLandTextureUnderFeet indoors).
    pub last_land_texture: HashMap<FormId, u32>,
}
