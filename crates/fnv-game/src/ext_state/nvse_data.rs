//! What `nvse_data` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use fnv_sim::FormId;

/// Clone ids: from here for a clone that belongs to no plugin (GetSourceModIndex 255);
/// the calling script's (mod index 0 for a runtime script) from [`CLONE_LOCAL`]
/// [observed: TempCloneForm with and without indexToCallingScript].
pub const CLONE_BASE: u32 = 0xFE00_0000;

pub const CLONE_LOCAL: u32 = 0x00FE_0000;

/// A new revision number, never handed out before in this process ([`Game::clones_revision`]).
pub fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Game<'_> {
    /// The original a clone was made from, through clones of clones; the form itself
    /// otherwise.
    pub fn unclone(&self, mut f: FormId) -> FormId {
        while let Some(&o) = self.clones.get(&f) {
            f = o;
        }
        f
    }

    pub fn clones(&self) -> &std::collections::HashMap<FormId, FormId> {
        &self.clones
    }

    /// Snapshot `source`'s session `MODL/` override (if any) onto `clone` at
    /// `TempCloneForm` creation time so pre-clone `SetModelPath` / `SetIdleAnimPath`
    /// edits carry onto `clone`, while post-clone edits to `source` remain isolated
    /// [observed: `w4g_02_tempcloneform_world_proj_csty`,
    /// `w4g_13_isidleplaying_and_idle_replace`].
    pub fn snapshot_model_path(&mut self, source: FormId, clone: FormId) {
        if let Some(val) = self.field_overrides.get(&(source, "MODL/".into())).cloned() {
            self.field_overrides.insert((clone, "MODL/".into()), val);
        }
    }
}
