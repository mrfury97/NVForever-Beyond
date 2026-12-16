// SPDX-License-Identifier: MIT OR Apache-2.0
//! API 0.4 motion-tier benchmark guest (fnv-codemod
//! runtime/motion_bench_tests.rs, design code-mods-0.4-animation.md §11 M2).
//!
//! Gameplay init claims the pose of every actor 0x100.. 0x100+N named by the
//! package file `data/actors.txt`. The motion instance runs one workload of
//! `kernels.rs` per actor per prepare call, chosen by the first byte of the
//! actor's state, and returns its result after that byte (f32, little endian)
//! so the work is kept.
use nvforever_codemod::export_codemod_v04;
use nvforever_codemod::types::Vec3;
use nvforever_codemod::v04::{
    anim_assets, motion_kernels, motion_types, pose_control, ActorFrameIn, ActorPost, ClaimBones,
    ClaimSpec, CodeModV04, FeatureMatrix, IndexKind, MotionOut, PoseOut,
};
use std::sync::OnceLock;

#[allow(dead_code)]
mod kernels;

struct MotionBench;

fn bench() -> &'static kernels::Bench {
    static BENCH: OnceLock<kernels::Bench> = OnceLock::new();
    BENCH.get_or_init(kernels::Bench::new)
}

/// The database uploaded to the host's `motion-kernels`, indexed.
static MATRIX: OnceLock<FeatureMatrix> = OnceLock::new();

fn kernel_search(t: f32) -> f32 {
    let Some(m) = MATRIX.get() else {
        return -1.0;
    };
    let q = kernels::query(&bench().db, t);
    motion_kernels::nearest(*m, &q, &[], &[], 1)
        .ok()
        .and_then(|r| r.first().map(|&(row, _)| row as f32))
        .unwrap_or(-1.0)
}

impl CodeModV04 for MotionBench {
    fn init() -> Result<(), String> {
        if motion_types::in_motion_tier() {
            // Build the clips and database before the first measured call,
            // and hand the database to the host.
            let db = &bench().db;
            let m = motion_kernels::upload_matrix(
                kernels::DB_FRAMES as u32,
                kernels::DB_DIMS as u32,
                db,
            )
            .map_err(|e| e.message)?;
            motion_kernels::build_index(m, IndexKind::AabbTree).map_err(|e| e.message)?;
            let _ = MATRIX.set(m);
            return Ok(());
        }
        let text = anim_assets::read_package_file("data/actors.txt").map_err(|e| e.message)?;
        let count: u32 = String::from_utf8_lossy(&text)
            .trim()
            .parse()
            .map_err(|_| "data/actors.txt: not a number".to_string())?;
        for i in 0..count {
            pose_control::claim_pose(
                0x100 + i,
                &ClaimSpec {
                    bones: ClaimBones::All,
                    extra: Vec::new(),
                    priority: 1,
                    vanilla_as_input: false,
                },
            )
            .map_err(|e| e.message)?;
        }
        Ok(())
    }

    fn on_motion_prepare(_dt: f32, frames: Vec<ActorFrameIn>) -> Vec<MotionOut> {
        let bench = bench();
        frames
            .into_iter()
            .map(|f| {
                let kind = f.state.first().copied().unwrap_or(kernels::ALL);
                let t = f.root.pos.x + f.actor as f32 * 0.01;
                let v = if kind == kernels::KERNEL_SEARCH {
                    kernel_search(t)
                } else {
                    bench.run(kind, t)
                };
                let mut state = vec![kind];
                state.extend_from_slice(&v.to_le_bytes());
                MotionOut {
                    actor: f.actor,
                    state,
                    displacement: Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    facing: None,
                    pass_through: false,
                    view: None,
                }
            })
            .collect()
    }

    fn on_pose_finalize(_dt: f32, _posts: Vec<ActorPost>) -> Vec<PoseOut> {
        Vec::new()
    }
}

export_codemod_v04!(MotionBench);
