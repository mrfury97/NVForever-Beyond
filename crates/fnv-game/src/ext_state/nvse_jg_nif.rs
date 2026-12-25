//! What `nvse_jg_nif` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;

/// Engine-owned runtime reference FormIDs for JohnnyGuitar NVSE's built-in 3D camera
/// overlay references (`JG_CameraOverlayRef_PreIS` and `JG_CameraOverlayRef_PreUI`),
/// reserved in `[CAMERA_OVERLAY_BASE, LAMBDA_BASE)` (`0xFE7F_0000..0xFE80_0000`),
/// disjoint from `CLONE_BASE` (`0xFE00_0000..0xFE20_0000`), `COMPILED_BASE`
/// (`0xFE20_0000..0xFE40_0000`), `TEMP_REF_BASE` (`0xFE40_0000..0xFE7F_0000`),
/// `LAMBDA_BASE` / `MADE_PACKAGE_BASE` (`0xFE80_0000..0xFF00_0000`), and
/// `FormId::FIRST_DYNAMIC` (`0xFF00_0000..`) [design; docs/spec-notes/ext-jg-nif-camera.md].
pub const CAMERA_OVERLAY_PRE_IS: FormId = FormId(crate::game::CAMERA_OVERLAY_BASE + 1);

pub const CAMERA_OVERLAY_PRE_UI: FormId = FormId(crate::game::CAMERA_OVERLAY_BASE + 2);

/// Return the EditorID of a built-in JohnnyGuitar camera overlay reference, if `f` is one.
pub fn camera_overlay_edid(f: FormId) -> Option<&'static str> {
    match f {
        CAMERA_OVERLAY_PRE_IS => Some("JG_CameraOverlayRef_PreIS"),
        CAMERA_OVERLAY_PRE_UI => Some("JG_CameraOverlayRef_PreUI"),
        _ => None,
    }
}

/// Whether `f` is one of JohnnyGuitar's built-in camera overlay references.
pub fn is_camera_overlay_ref(f: FormId) -> bool {
    camera_overlay_edid(f).is_some()
}

impl Game<'_> {
    /// The engine tells where a hit on `target` struck, in the world (a shot's or a blow's
    /// point of impact), for Get3DDistanceFromHitToNiNode.
    pub fn note_hit_point(&mut self, target: FormId, at: [f32; 3]) {
        self.extra.entry(target).or_default().hit_point = Some(at);
    }
}
