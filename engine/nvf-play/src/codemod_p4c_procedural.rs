//! Code Mods API 0.4 — Cut 4B Pillar 4 (`procedural-gfx`) play-layer bridge.
//!
//! Enforces per-frame op and upload-byte budgets per mod, queues validated commands
//! for the live Bevy consumer (`engine/nvforever/src/codemod_procedural.rs`), and
//! tracks individual `ReleaseHandles` separately from full `RetireOwner`.

use bevy::prelude::*;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase4c_procedural::{
    Phase4cProceduralCommand, Phase4cProceduralHost, MAX_CANVAS_OPS_PER_FRAME_PER_MOD,
    MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Default)]
struct Inner {
    commands: VecDeque<Phase4cProceduralCommand>,
    /// Tracked texture byte sizes per `(mod_id, owner_gen, token)` for per-frame upload budget.
    texture_bytes: BTreeMap<(String, u64, u64), usize>,
    /// Per-mod op count consumed in the current frame.
    frame_ops_by_mod: BTreeMap<String, usize>,
    /// Per-mod upload bytes consumed in the current frame.
    frame_upload_bytes_by_mod: BTreeMap<String, usize>,
}

#[derive(Resource, Clone, Default)]
pub struct Phase4cProceduralBridge {
    inner: Arc<Mutex<Inner>>,
}

impl Phase4cProceduralBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reset per-frame op and byte upload budgets at the start of each render/update frame.
    pub fn reset_frame_budgets(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.frame_ops_by_mod.clear();
        inner.frame_upload_bytes_by_mod.clear();
    }

    /// Drain all queued commands in exact FIFO order for the live Bevy consumer.
    pub fn drain_commands(&self) -> Vec<Phase4cProceduralCommand> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.commands.drain(..).collect()
    }

    /// Current queued command count (diagnostics/tests).
    pub fn pending_len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .commands
            .len()
    }
}

impl Phase4cProceduralHost for Phase4cProceduralBridge {
    fn execute(&self, command: Phase4cProceduralCommand) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        match &command {
            Phase4cProceduralCommand::CreateDynamicTexture {
                owner,
                token,
                width,
                height,
            } => {
                let bytes = (*width as usize)
                    .checked_mul(*height as usize)
                    .and_then(|px| px.checked_mul(4))
                    .ok_or_else(|| "dynamic texture byte overflow".to_owned())?;
                let used = inner
                    .frame_upload_bytes_by_mod
                    .get(owner.mod_id.as_ref())
                    .copied()
                    .unwrap_or(0);
                if used.saturating_add(bytes) > MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD {
                    return Err(format!(
                        "procedural-gfx per-frame upload budget exceeded (max {MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD} bytes/frame)"
                    ));
                }
                inner
                    .frame_upload_bytes_by_mod
                    .insert(owner.mod_id.to_string(), used.saturating_add(bytes));
                inner
                    .texture_bytes
                    .insert((owner.mod_id.to_string(), owner.generation.0, token.get()), bytes);
            }
            Phase4cProceduralCommand::DrawCanvasOps { owner, token, ops } => {
                let key = (owner.mod_id.to_string(), owner.generation.0, token.get());
                let Some(&tex_bytes) = inner.texture_bytes.get(&key) else {
                    return Err(format!(
                        "dynamic texture handle {} not found for mod {}",
                        token.get(),
                        owner.mod_id
                    ));
                };
                let used_ops = inner
                    .frame_ops_by_mod
                    .get(owner.mod_id.as_ref())
                    .copied()
                    .unwrap_or(0);
                if used_ops.saturating_add(ops.len()) > MAX_CANVAS_OPS_PER_FRAME_PER_MOD {
                    return Err(format!(
                        "procedural-gfx per-frame op budget exceeded (max {MAX_CANVAS_OPS_PER_FRAME_PER_MOD} ops/frame)"
                    ));
                }
                let used_bytes = inner
                    .frame_upload_bytes_by_mod
                    .get(owner.mod_id.as_ref())
                    .copied()
                    .unwrap_or(0);
                if used_bytes.saturating_add(tex_bytes) > MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD {
                    return Err(format!(
                        "procedural-gfx per-frame upload budget exceeded (max {MAX_CANVAS_UPLOAD_BYTES_PER_FRAME_PER_MOD} bytes/frame)"
                    ));
                }
                inner
                    .frame_ops_by_mod
                    .insert(owner.mod_id.to_string(), used_ops.saturating_add(ops.len()));
                inner
                    .frame_upload_bytes_by_mod
                    .insert(owner.mod_id.to_string(), used_bytes.saturating_add(tex_bytes));
            }
            Phase4cProceduralCommand::DestroyDynamicTexture { owner, token } => {
                inner
                    .texture_bytes
                    .remove(&(owner.mod_id.to_string(), owner.generation.0, token.get()));
            }
            Phase4cProceduralCommand::ReleaseHandles { owner, released } => {
                for (tok, _) in released {
                    inner
                        .texture_bytes
                        .remove(&(owner.mod_id.to_string(), owner.generation.0, tok.get()));
                }
            }
            Phase4cProceduralCommand::RetireOwner { owner } => {
                let mod_id = owner.mod_id.as_ref();
                let gen = owner.generation.0;
                inner
                    .texture_bytes
                    .retain(|(m, g, _), _| !(m == mod_id && *g == gen));
            }
            Phase4cProceduralCommand::BindDynamicTexture { .. }
            | Phase4cProceduralCommand::CreateProceduralMesh { .. }
            | Phase4cProceduralCommand::UpdateProceduralMesh { .. }
            | Phase4cProceduralCommand::DestroyProceduralMesh { .. } => {}
        }
        inner.commands.push_back(command);
        Ok(())
    }
}

/// Helper for tests and engine diagnostics: check if a handle token is still tracked.
#[allow(dead_code)]
pub fn is_texture_tracked(
    bridge: &Phase4cProceduralBridge,
    mod_id: &str,
    owner_gen: u64,
    token: HandleToken,
) -> bool {
    bridge
        .inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .texture_bytes
        .contains_key(&(mod_id.to_owned(), owner_gen, token.get()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::phase4c_procedural::{CanvasOp, Rgba8};

    fn owner(id: &str, gen: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(gen),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn enforces_per_frame_op_and_upload_byte_budgets() {
        let bridge = Phase4cProceduralBridge::new();
        let o = owner("proc-mod", 1);
        let t1 = HandleToken::new(1).unwrap();
        // 1024x1024 RGBA8 = 4 MiB
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: o.clone(),
                token: t1,
                width: 1024,
                height: 1024,
            })
            .unwrap();
        // 3 draws = 12 MiB -> total 16 MiB (exact limit)
        for _ in 0..3 {
            bridge
                .execute(Phase4cProceduralCommand::DrawCanvasOps {
                    owner: o.clone(),
                    token: t1,
                    ops: vec![CanvasOp::Clear(Rgba8 { r: 1, g: 2, b: 3, a: 255 })],
                })
                .unwrap();
        }
        // 4th draw would be 20 MiB -> rejected!
        assert!(bridge
            .execute(Phase4cProceduralCommand::DrawCanvasOps {
                owner: o.clone(),
                token: t1,
                ops: vec![CanvasOp::Clear(Rgba8 { r: 1, g: 2, b: 3, a: 255 })],
            })
            .is_err());

        // Resetting frame budget allows drawing again.
        bridge.reset_frame_budgets();
        bridge
            .execute(Phase4cProceduralCommand::DrawCanvasOps {
                owner: o.clone(),
                token: t1,
                ops: vec![CanvasOp::Clear(Rgba8 { r: 1, g: 2, b: 3, a: 255 })],
            })
            .unwrap();

        // Owner retirement drops tracked texture for gen 1 only.
        let o2 = owner("proc-mod", 2);
        let t2 = HandleToken::new(2).unwrap();
        bridge
            .execute(Phase4cProceduralCommand::CreateDynamicTexture {
                owner: o2.clone(),
                token: t2,
                width: 64,
                height: 64,
            })
            .unwrap();
        bridge
            .execute(Phase4cProceduralCommand::RetireOwner { owner: o })
            .unwrap();
        assert!(!is_texture_tracked(&bridge, "proc-mod", 1, t1));
        assert!(is_texture_tracked(&bridge, "proc-mod", 2, t2));
    }
}
