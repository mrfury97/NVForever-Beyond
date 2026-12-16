// SPDX-License-Identifier: MIT OR Apache-2.0
//! API 0.4 motion-tier test guest (fnv-codemod runtime/phase4a_tests.rs).
//!
//! Gameplay init claims pose and movement on actor 0x14 and reads a package
//! file. The motion instance moves each claimed actor by its desired velocity,
//! counts frames in its per-actor state, notes whether it stands on the ground and writes
//! bone 0. It stores how many events each frame carried, emits a left
//! footstep for an actor whose frame had events (and checks a key for an
//! actor not sent is refused), and emits `land` from finalize. With
//! `physics.rig` it creates a rig on the player and, each prepare, powers
//! body 1 towards an identity target and pushes body 0. A negative `dt`
//! spins forever so the host's epoch budget fires.
use nvforever_codemod::export_codemod_v04;
use nvforever_codemod::types::{Quat, Vec3};
use nvforever_codemod::v04::{
    anim_assets, anim_events, motion_types, movement_control, physical_rig, pose_control,
    ActorFrameIn, ActorPost, AnimKey, BodyMode, BonePose, ClaimBones, ClaimSpec, CodeModV04,
    Foot, MotionOut, MotorTarget, PoseOut, RootMotionMode,
};

const PLAYER: u32 = 0x14;

struct M1Fixture;

impl CodeModV04 for M1Fixture {
    fn init() -> Result<(), String> {
        if motion_types::in_motion_tier() {
            nvforever_codemod::log::write(nvforever_codemod::log::Level::Info, "motion init");
            return Ok(());
        }
        let bytes = anim_assets::read_package_file("data/clip.bin").map_err(|e| e.message)?;
        nvforever_codemod::log::write(
            nvforever_codemod::log::Level::Info,
            &format!("clip bytes {}", bytes.len()),
        );
        // Built once, kept in the cache: written the first time, read after.
        match anim_assets::read_cache_file("m1-index.bin") {
            Ok(None) => anim_assets::write_cache_file("m1-index.bin", &bytes[..4])
                .map_err(|e| e.message)?,
            Ok(Some(cached)) if cached.len() != 4 => return Err("cache file changed".into()),
            Ok(Some(_)) => {}
            Err(e) => return Err(format!("cache: {}", e.message)),
        }
        if anim_assets::write_cache_file("../escape", b"x").is_ok() {
            return Err("a cache name with a path must be refused".into());
        }
        pose_control::claim_pose(
            PLAYER,
            &ClaimSpec {
                bones: ClaimBones::All,
                extra: Vec::new(),
                priority: 10,
                vanilla_as_input: true,
            },
        )
        .map_err(|e| e.message)?;
        if pose_control::claim_pose(
            PLAYER,
            &ClaimSpec {
                bones: ClaimBones::UpperBody,
                extra: Vec::new(),
                priority: 1,
                vanilla_as_input: false,
            },
        )
        .is_ok()
        {
            return Err("second pose claim on one actor must fail".into());
        }
        movement_control::claim_movement(PLAYER, RootMotionMode::ModDisplacement)
            .map_err(|e| e.message)?;
        // Only when the manifest grants physics.rig; the others test without it.
        let _ = physical_rig::create_rig(PLAYER);
        Ok(())
    }

    fn on_motion_prepare(dt: f32, frames: Vec<ActorFrameIn>) -> Vec<MotionOut> {
        if dt < 0.0 {
            #[allow(clippy::empty_loop)]
            loop {}
        }
        for f in &frames {
            if physical_rig::set_modes(f.actor, &[(1, BodyMode::Powered)]).is_ok() {
                let _ = physical_rig::set_targets(
                    f.actor,
                    &[MotorTarget {
                        body: 1,
                        rot: Quat {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                            w: 1.0,
                        },
                        stiffness: 100.0,
                        damping: 10.0,
                        max_torque: 50.0,
                    }],
                );
                let _ = physical_rig::impulse_at(
                    f.actor,
                    0,
                    f.root.pos,
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 10.0,
                    },
                );
                // Refused: not a rotation.
                let _ = physical_rig::set_targets(
                    f.actor,
                    &[MotorTarget {
                        body: 1,
                        rot: Quat {
                            x: 0.0,
                            y: 0.0,
                            z: 0.0,
                            w: 0.0,
                        },
                        stiffness: 1.0,
                        damping: 1.0,
                        max_torque: 1.0,
                    }],
                );
            }
        }
        let mut out: Vec<MotionOut> = frames
            .iter()
            .map(|f| {
                let mut state = f.state.clone();
                let count = state.first().copied().unwrap_or(0).wrapping_add(1);
                state = vec![count, u8::from(f.ground.grounded), f.events.len() as u8];
                if !f.events.is_empty() {
                    let _ = anim_events::emit(f.actor, &AnimKey::Footstep(Foot::Left));
                    if anim_events::emit(0x99, &AnimKey::Land).is_ok() {
                        let _ = anim_events::emit(f.actor, &AnimKey::Sound("wrong".into()));
                    }
                }
                let v = f.intent.desired_velocity;
                MotionOut {
                    actor: f.actor,
                    state,
                    displacement: Vec3 {
                        x: v.x * dt,
                        y: v.y * dt,
                        z: v.z * dt,
                    },
                    facing: Some(f.intent.desired_facing),
                    pass_through: false,
                    view: None,
                }
            })
            .collect();
        // Never sent: the host must refuse it and keep the rest.
        out.push(MotionOut {
            actor: 0x99,
            state: Vec::new(),
            displacement: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            facing: None,
            pass_through: false,
            view: None,
        });
        out
    }

    fn on_pose_finalize(_dt: f32, posts: Vec<ActorPost>) -> Vec<PoseOut> {
        for p in &posts {
            let _ = anim_events::emit(p.actor, &AnimKey::Land);
        }
        posts
            .into_iter()
            .map(|p| {
                let mut pose = p
                    .vanilla_pose
                    .unwrap_or_else(|| vec![BonePose::IDENTITY; 2]);
                if let Some(root) = pose.first_mut() {
                    root.pos.z += 1.0 + p.actual_displacement.x;
                }
                PoseOut::masked(p.actor, pose, [0])
            })
            .collect()
    }
}

export_codemod_v04!(M1Fixture);
