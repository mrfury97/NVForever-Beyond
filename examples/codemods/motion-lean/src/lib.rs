// SPDX-License-Identifier: MIT OR Apache-2.0
//! Motion Lean: an API 0.4 example (see README.md).

use std::sync::Mutex;

use nvforever_codemod::export_codemod_v04;
use nvforever_codemod::log::{self, Level};
use nvforever_codemod::types::{Quat, Vec3};
use nvforever_codemod::v04::{
    motion_types, movement_control, pose_control, ActorFrameIn, ActorPost,
    ClaimBones, ClaimSpec, CodeModV04, MotionOut, PoseOut, RootMotionMode,
};

/// The player's reference.
const PLAYER: u32 = 0x14;
/// Radians of lean per unit/s² of sideways acceleration.
const LEAN_PER_ACCEL: f32 = 0.000_35;
const MAX_LEAN: f32 = 0.22;
/// How fast the lean follows its target, per second.
const LEAN_RATE: f32 = 6.0;

/// Motion-instance memory: the spine bones of the last skeleton seen, the lean
/// to apply at finalize and what has been logged once.
struct Motion {
    spine: Vec<u32>,
    lean: f32,
    said_pose: bool,
}

static MOTION: Mutex<Motion> = Mutex::new(Motion {
    spine: Vec::new(),
    lean: 0.0,
    said_pose: false,
});

fn info(message: &str) {
    log::write(Level::Info, message);
}

/// State blob: last velocity x, y and the lean, little-endian f32.
fn read_state(state: &[u8]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (i, v) in out.iter_mut().enumerate() {
        if let Some(bytes) = state.get(i * 4..i * 4 + 4) {
            *v = f32::from_le_bytes(bytes.try_into().unwrap());
        }
    }
    out
}

fn write_state(values: [f32; 3]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// A turn of `angle` radians about the bone's own X axis.
fn about_x(angle: f32) -> Quat {
    let (s, c) = (angle / 2.0).sin_cos();
    Quat {
        x: s,
        y: 0.0,
        z: 0.0,
        w: c,
    }
}

struct MotionLean;

impl CodeModV04 for MotionLean {
    fn init() -> Result<(), String> {
        if motion_types::in_motion_tier() {
            return Ok(());
        }
        pose_control::claim_pose(
            PLAYER,
            &ClaimSpec {
                bones: ClaimBones::All,
                extra: Vec::new(),
                priority: 50,
                vanilla_as_input: true,
            },
        )
        .map_err(|e| e.message)?;
        movement_control::claim_movement(PLAYER, RootMotionMode::ModDisplacement)
            .map_err(|e| e.message)?;
        info("motion-lean: claimed the player's pose and movement");
        Ok(())
    }

    fn on_motion_prepare(dt: f32, frames: Vec<ActorFrameIn>) -> Vec<MotionOut> {
        let mut motion = MOTION.lock().unwrap();
        let mut out = Vec::with_capacity(frames.len());
        for frame in frames {
            // Sent with the first frame after a claim takes effect and again
            // whenever the skeleton is rebuilt.
            if let Some(skeleton) = &frame.skeleton {
                motion.spine = skeleton
                    .names
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.contains("Spine"))
                    .map(|(i, _)| i as u32)
                    .collect();
                info(&format!(
                    "motion-lean: skeleton of {} bones, {} spine bones, ground {}",
                    skeleton.names.len(),
                    motion.spine.len(),
                    if frame.ground.grounded { "found" } else { "not found" }
                ));
            }
            let [px, py, lean] = read_state(&frame.state);
            let v = frame.intent.desired_velocity;
            let (s, c) = frame.root.yaw.sin_cos();
            let accel = if dt > 0.0 {
                ((v.x - px) * c - (v.y - py) * s) / dt
            } else {
                0.0
            };
            let target = (-accel * LEAN_PER_ACCEL).clamp(-MAX_LEAN, MAX_LEAN);
            let lean = lean + (target - lean) * (LEAN_RATE * dt).min(1.0);
            if frame.actor == PLAYER {
                motion.lean = lean;
            }
            out.push(MotionOut {
                actor: frame.actor,
                state: write_state([v.x, v.y, lean]),
                displacement: Vec3 {
                    x: v.x * dt,
                    y: v.y * dt,
                    z: 0.0,
                },
                facing: None,
                pass_through: false,
                view: None,
            });
        }
        out
    }

    fn on_pose_finalize(_dt: f32, posts: Vec<ActorPost>) -> Vec<PoseOut> {
        let mut motion = MOTION.lock().unwrap();
        let mut out = Vec::new();
        for post in posts {
            let Some(mut pose) = post.vanilla_pose else {
                continue;
            };
            if motion.spine.is_empty() {
                continue;
            }
            let share = motion.lean / motion.spine.len() as f32;
            for &bone in &motion.spine {
                if let Some(b) = pose.get_mut(bone as usize) {
                    b.rot = mul(b.rot, about_x(share));
                }
            }
            if !motion.said_pose {
                motion.said_pose = true;
                info(&format!(
                    "motion-lean: posing {} spine bones of {}",
                    motion.spine.len(),
                    pose.len()
                ));
            }
            out.push(PoseOut::masked(
                post.actor,
                pose,
                motion.spine.iter().copied(),
            ));
        }
        out
    }
}

export_codemod_v04!(MotionLean);
