// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::types::Vec3;
use nvforever_codemod::v02::Quat;
use nvforever_codemod::v03::{
    anim_ik, ActiveRagdollSpec, CodeModV03, IkLimb, IkSolver, IkSubject, IkTargetSpec,
    RagdollBoneGroup, SkinnedRigSpec,
};
use nvforever_codemod::export_codemod_v03;

struct P5Fixture;

impl CodeModV03 for P5Fixture {
    fn init() -> Result<(), String> {
        let rig = anim_ik::spawn_skinned_rig(&SkinnedRigSpec {
            asset_path: "assets/automaton.glb".into(),
            pos: Vec3 {
                x: 100.0,
                y: 200.0,
                z: 50.0,
            },
            rot: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            scale: 1.5,
            initial_clip: Some("idle_sway".into()),
            looping: true,
            speed: 1.0,
        })
        .map_err(|e| e.message)?;

        anim_ik::set_rig_transform(
            rig,
            Vec3 {
                x: 105.0,
                y: 210.0,
                z: 55.0,
            },
            Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            1.75,
        )
        .map_err(|e| e.message)?;

        anim_ik::play_rig_clip(rig, "arm_wave", 0.65, 1.25, true, 0.25).map_err(|e| e.message)?;
        anim_ik::stop_rig_clip(rig, "idle_sway", 0.4).map_err(|e| e.message)?;

        anim_ik::set_rig_joint_override(
            rig,
            "Head",
            Vec3 {
                x: 0.0,
                y: 15.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            0.8,
        )
        .map_err(|e| e.message)?;
        anim_ik::clear_rig_joint_override(rig, "Head").map_err(|e| e.message)?;

        anim_ik::set_ik_target(
            "rig_reach",
            &IkTargetSpec {
                subject: IkSubject::Rig(rig),
                solver: IkSolver::TwoBone,
                limb: IkLimb::CustomChain,
                chain_bones: vec!["ShoulderR".into(), "ElbowR".into(), "HandR".into()],
                target_pos: Vec3 {
                    x: 120.0,
                    y: 220.0,
                    z: 90.0,
                },
                pole_vec: Some(Vec3 {
                    x: 100.0,
                    y: 190.0,
                    z: 80.0,
                }),
                weight: 0.9,
                iterations: 6,
            },
        )
        .map_err(|e| e.message)?;

        anim_ik::set_ik_target(
            "actor_look",
            &IkTargetSpec {
                subject: IkSubject::Actor(0x14),
                solver: IkSolver::Fabrik,
                limb: IkLimb::HeadLook,
                chain_bones: Vec::new(),
                target_pos: Vec3 {
                    x: 150.0,
                    y: 250.0,
                    z: 100.0,
                },
                pole_vec: None,
                weight: 1.0,
                iterations: 8,
            },
        )
        .map_err(|e| e.message)?;

        anim_ik::clear_ik_target("actor_look").map_err(|e| e.message)?;

        anim_ik::set_active_ragdoll(
            "flinch_upper",
            ActiveRagdollSpec {
                actor: 0x14,
                bone_group: RagdollBoneGroup::UpperBody,
                blend_weight: 0.75,
                stiffness: 55.0,
                damping: 7.5,
                max_angle_deg: 35.0,
            },
        )
        .map_err(|e| e.message)?;

        anim_ik::impulse_active_ragdoll(
            0x14,
            RagdollBoneGroup::UpperBody,
            Vec3 {
                x: 200.0,
                y: -150.0,
                z: 40.0,
            },
            0.6,
        )
        .map_err(|e| e.message)?;

        anim_ik::clear_active_ragdoll("flinch_upper").map_err(|e| e.message)?;
        anim_ik::clear_all_ik_targets().map_err(|e| e.message)?;
        anim_ik::destroy_skinned_rig(rig).map_err(|e| e.message)?;

        Ok(())
    }
}

export_codemod_v03!(P5Fixture);
