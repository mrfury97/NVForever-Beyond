//! Code Mods 0.3 Pillar 5 (`anim-ik` / `anim.rig`) engine subsystem:
//! - Skinned & animated `.glb`/`.gltf` rigs with multi-clip blend trees (up to 4
//!   simultaneous clips per rig, `STEP`/`LINEAR`/`CUBICSPLINE`, shortest-arc slerp)
//!   and per-joint procedural overrides.
//! - Analytical 2-bone IK (`solve_two_bone_ik`) and iterative FABRIK IK
//!   (`solve_fabrik_ik`) layered cleanly with `BoneOverrides` on vanilla/Phase-2C
//!   actor skeletons and applied in-frame on spawned `.glb` rigs.
//! - Active physics-blended ragdolls (damped angular spring-damper dynamics excited
//!   by `impulse-active-ragdoll` and combat `ActorPush` hits, blended via
//!   `BoneOverrides` without disturbing vanilla death `ragdoll.rs`).

use crate::codemod_gltf::{
    load_and_spawn_gltf_skinned, ParsedGltfAnimChannel, ParsedGltfAnimTrack,
    ParsedGltfAnimation, ParsedGltfInterpolation,
};
use crate::limbs::ActorRig;
use crate::player_body::PlayerBody;
use crate::ragdoll::Corpse;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_assets::actor::LiveSkeleton;
use nvf_assets::bone_overrides::{BoneOverridePlugin, BoneOverrideSystems, BoneOverrides};
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2c::Phase2cBridge;
use nvf_play::codemod_p3e::{
    fnv_codemod, ActiveIkLayer, Phase3eBridge, Phase3eEngineOp,
};
use nvf_play::combat::ActorPush;
use nvf_play::DrawOnly;
use std::collections::{BTreeMap, HashMap, HashSet};

use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase3e::{
    IkLimb, IkSolver, IkSubject, RagdollBoneGroup, MAX_ACTIVE_CLIPS_PER_RIG,
};

const PLAYER_REF: u32 = FormId::PLAYER_REF.0;
const RAGDOLL_MAX_SUBSTEP: f32 = 1.0 / 120.0;
const ANIM_IK_OVERRIDE_PREFIX: &str = "anim_ik:";

pub struct CodemodAnimIkPlugin;

impl Plugin for CodemodAnimIkPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<BoneOverridePlugin>() {
            app.add_plugins(BoneOverridePlugin);
        }
        app.init_resource::<AnimIkRuntime>()
            .init_resource::<AnimIkV04Runtime>()
            .add_systems(
                Update,
                (
                    drain_anim_ik_ops,
                    advance_skinned_rigs_and_springs,
                    drive_anim_ik_v04,
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                prepare_anim_ik_actors
                    .after(crate::nif_mirror::MirrorSystems)
                    .in_set(BoneOverrideSystems::BeforeRecord),
            )
            .add_systems(
                PostUpdate,
                apply_anim_ik_actor_overrides.in_set(BoneOverrideSystems::Visual),
            );
    }
}

/// One active clip layer in a skinned rig's multi-clip blend tree.
#[derive(Clone, Debug)]
pub struct RigClipLayer {
    pub clip_index: usize,
    pub clip_name: String,
    pub time: f32,
    pub speed: f32,
    pub looping: bool,
    pub current_weight: f32,
    pub target_weight: f32,
    pub blend_rate: f32,
    pub stopping: bool,
}

/// Per-joint procedural override on a spawned `.glb` rig.
#[derive(Clone, Copy, Debug)]
pub struct RigJointOverride {
    pub rot_euler_deg: [f32; 3],
    pub pos_offset: [f32; 3],
    pub weight: f32,
}

/// Live spawned `.glb`/`.gltf` skinned rig state.
pub struct LiveSkinnedRig {
    #[allow(dead_code)]
    pub owner: OwnerScope,
    pub root: Entity,
    pub root_transform: Transform,
    pub node_entities: BTreeMap<usize, Entity>,
    pub node_base_transforms: BTreeMap<usize, Transform>,
    pub node_parents: BTreeMap<usize, Option<usize>>,
    pub named_nodes: BTreeMap<String, usize>,
    pub animations: Vec<ParsedGltfAnimation>,
    pub active_clips: Vec<RigClipLayer>,
    pub joint_overrides: BTreeMap<usize, RigJointOverride>,
    pub morphs: Vec<crate::codemod_gltf::RigMorph>,
    /// Synthetic world-reference FormID registered in `PhysWorld` and `Phase4bBridge`
    /// so VATS object targeting can discover and hit this rig.
    pub vats_ref_id: Option<u32>,
}

fn rig_collider_box(center: [f32; 3], scale: f32) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let [cx, cy, cz] = center;
    let s = scale.abs().max(0.25);
    let (hx, hy, hz) = (24.0 * s, 24.0 * s, 64.0 * s);
    let verts = vec![
        [cx - hx, cy - hy, cz],
        [cx + hx, cy - hy, cz],
        [cx + hx, cy + hy, cz],
        [cx - hx, cy + hy, cz],
        [cx - hx, cy - hy, cz + hz * 2.0],
        [cx + hx, cy - hy, cz + hz * 2.0],
        [cx + hx, cy + hy, cz + hz * 2.0],
        [cx - hx, cy + hy, cz + hz * 2.0],
    ];
    let indices = vec![
        [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
        [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
        [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
    ];
    (verts, indices)
}

impl LiveSkinnedRig {
    fn find_clip_index(&self, name: &str) -> Option<usize> {
        self.animations
            .iter()
            .position(|a| a.name == name)
            .or_else(|| {
                self.animations
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(name))
            })
    }

    fn find_node_index(&self, name: &str) -> Option<usize> {
        self.named_nodes.get(name).copied().or_else(|| {
            self.named_nodes
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, &v)| v)
        })
    }

    fn play_clip(
        &mut self,
        clip_name: &str,
        weight: f32,
        speed: f32,
        looping: bool,
        blend_secs: f32,
    ) {
        let Some(clip_index) = self.find_clip_index(clip_name) else {
            return;
        };
        let target_weight = weight.clamp(0.0, 1.0);
        let blend_rate = if blend_secs > 1e-4 {
            1.0 / blend_secs
        } else {
            f32::INFINITY
        };
        if let Some(existing) = self
            .active_clips
            .iter_mut()
            .find(|c| c.clip_index == clip_index)
        {
            existing.speed = speed;
            existing.looping = looping;
            existing.target_weight = target_weight;
            existing.blend_rate = blend_rate;
            existing.stopping = false;
            if blend_secs <= 1e-4 {
                existing.current_weight = target_weight;
            }
            return;
        }
        if self.active_clips.len() >= MAX_ACTIVE_CLIPS_PER_RIG {
            if let Some((drop_idx, _)) = self
                .active_clips
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.current_weight.total_cmp(&b.1.current_weight))
            {
                self.active_clips.remove(drop_idx);
            }
        }
        self.active_clips.push(RigClipLayer {
            clip_index,
            clip_name: self.animations[clip_index].name.clone(),
            time: 0.0,
            speed,
            looping,
            current_weight: if blend_secs <= 1e-4 {
                target_weight
            } else {
                0.0
            },
            target_weight,
            blend_rate,
            stopping: false,
        });
    }

    fn stop_clip(&mut self, clip_name: &str, blend_out_secs: f32) {
        if blend_out_secs <= 1e-4 {
            self.active_clips
                .retain(|c| !c.clip_name.eq_ignore_ascii_case(clip_name));
            return;
        }
        for c in &mut self.active_clips {
            if c.clip_name.eq_ignore_ascii_case(clip_name) {
                c.target_weight = 0.0;
                c.blend_rate = 1.0 / blend_out_secs;
                c.stopping = true;
            }
        }
    }
}

/// Semi-implicit Euler damped angular spring for active ragdoll flinching/stumbling.
#[derive(Clone, Copy, Debug, Default)]
pub struct ActiveRagdollSpring {
    /// Angular deflection (pitch, yaw, roll) in radians.
    pub theta: Vec3,
    /// Angular velocity in rad/s.
    pub omega: Vec3,
    /// Remaining active impulse timer in seconds.
    pub active_timer: f32,
}

impl ActiveRagdollSpring {
    /// Excite the spring with a game-space impulse vector (`dv`).
    pub fn apply_impulse(&mut self, impulse: Vec3, duration_secs: f32) {
        if !impulse.is_finite() {
            return;
        }
        // Convert linear hit impulse into angular pitch/roll kick (Z-up game space ->
        // pitch around X from forward/back Y, roll around Y from lateral X, twist Z).
        let scale = 0.015;
        let kick = Vec3::new(
            (-impulse.y * scale).clamp(-12.0, 12.0),
            (impulse.x * scale).clamp(-12.0, 12.0),
            (impulse.z * 0.008).clamp(-8.0, 8.0),
        );
        self.omega += kick;
        self.active_timer = self.active_timer.max(duration_secs.clamp(0.05, 5.0));
    }

    /// Advance spring-damper physics by `dt` seconds with stable substepping.
    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32, max_angle_deg: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let max_rad = max_angle_deg.to_radians().clamp(0.05, 1.5);
        let mut rem = dt.min(0.1);
        while rem > 1e-6 {
            let h = rem.min(RAGDOLL_MAX_SUBSTEP);
            let acc = -stiffness * self.theta - damping * self.omega;
            self.omega += acc * h;
            self.theta += self.omega * h;
            let mag = self.theta.length();
            if mag > max_rad && mag.is_finite() {
                self.theta = (self.theta / mag) * max_rad;
                self.omega *= 0.5;
            }
            rem -= h;
        }
        if !self.theta.is_finite() || !self.omega.is_finite() {
            self.theta = Vec3::ZERO;
            self.omega = Vec3::ZERO;
        }
        self.active_timer = (self.active_timer - dt).max(0.0);
        if self.active_timer <= 0.0
            && self.theta.length_squared() < 1e-6
            && self.omega.length_squared() < 1e-6
        {
            self.theta = Vec3::ZERO;
            self.omega = Vec3::ZERO;
        }
    }

    pub fn is_at_rest(&self) -> bool {
        self.active_timer <= 0.0
            && self.theta.length_squared() < 1e-6
            && self.omega.length_squared() < 1e-6
    }

    pub fn deflection_quat(&self) -> Quat {
        Quat::from_euler(EulerRot::XYZ, self.theta.x, self.theta.y, self.theta.z).normalize()
    }
}

/// Synthetic world-reference FormID base for spawned Code Mods skinned rigs so VATS
/// object targeting maps `FormId -> HandleToken` without aliasing raw tokens.
const RIG_VATS_REF_BASE: u32 = 0x7EA0_0000;

#[derive(Resource, Default)]
pub struct AnimIkRuntime {
    pub rigs: BTreeMap<(OwnerScope, HandleToken), LiveSkinnedRig>,
    pub springs: HashMap<(u32, RagdollBoneGroup), ActiveRagdollSpring>,
    pub tracked_actors: HashSet<Entity>,
    pub active_override_mods: HashSet<String>,
    pub retired_override_mods: Vec<String>,
    next_rig_ref_seq: u32,
}

fn game_transform_to_bevy(pos: [f32; 3], rot: [f32; 4], scale: f32) -> Transform {
    let bevy_pos = nvf_play::space::to_bevy(pos);
    let q = Quat::from_xyzw(rot[0], rot[1], rot[2], rot[3]).normalize();
    let z_to_y = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let bevy_rot = (z_to_y * q * z_to_y.conjugate()).normalize();
    Transform {
        translation: bevy_pos,
        rotation: bevy_rot,
        scale: Vec3::splat(scale),
    }
}

/// Evaluate a single glTF animation channel at time `t` (`STEP`, `LINEAR`, `CUBICSPLINE`).
pub fn evaluate_channel(
    ch: &ParsedGltfAnimChannel,
    t: f32,
) -> (Option<Vec3>, Option<Quat>, Option<Vec3>) {
    let ts = &ch.timestamps;
    if ts.is_empty() {
        return (None, None, None);
    }
    let last = ts.len() - 1;
    let (idx0, idx1, alpha, dt) = if t <= ts[0] || last == 0 {
        (0, 0, 0.0_f32, 0.0_f32)
    } else if t >= ts[last] {
        (last, last, 0.0_f32, 0.0_f32)
    } else {
        let i1 = ts.partition_point(|&x| x <= t).clamp(1, last);
        let i0 = i1 - 1;
        let span = (ts[i1] - ts[i0]).max(1e-6);
        let u = ((t - ts[i0]) / span).clamp(0.0, 1.0);
        (i0, i1, u, span)
    };

    match &ch.track {
        ParsedGltfAnimTrack::Weights { .. } => (None, None, None),
        ParsedGltfAnimTrack::Translation(vals) => {
            let v = sample_vec3_track(vals, ch.interpolation, idx0, idx1, alpha, dt);
            (Some(v), None, None)
        }
        ParsedGltfAnimTrack::Scale(vals) => {
            let v = sample_vec3_track(vals, ch.interpolation, idx0, idx1, alpha, dt);
            (None, None, Some(v))
        }
        ParsedGltfAnimTrack::Rotation(vals) => {
            let q = sample_quat_track(vals, ch.interpolation, idx0, idx1, alpha, dt);
            (None, Some(q), None)
        }
    }
}

fn blend_morph_channel(weights: &mut [f32], ch: &ParsedGltfAnimChannel, time: f32, gain: f32) {
    let ParsedGltfAnimTrack::Weights { width, values } = &ch.track else {
        return;
    };
    let ts = &ch.timestamps;
    let a = ts.partition_point(|v| *v <= time).saturating_sub(1);
    let b = (a + 1).min(ts.len() - 1);
    let u = if ch.interpolation == ParsedGltfInterpolation::Step || a == b {
        0.
    } else {
        ((time - ts[a]) / (ts[b] - ts[a])).clamp(0., 1.)
    };
    for (i, w) in weights.iter_mut().enumerate() {
        let start = values[a * width + i];
        let end = values[b * width + i];
        *w += (start + (end - start) * u - *w) * gain.clamp(0., 1.);
    }
}

fn sample_vec3_track(
    vals: &[[f32; 3]],
    interp: ParsedGltfInterpolation,
    i0: usize,
    i1: usize,
    u: f32,
    dt: f32,
) -> Vec3 {
    match interp {
        ParsedGltfInterpolation::Step => Vec3::from_array(vals[i0]),
        ParsedGltfInterpolation::Linear => {
            Vec3::from_array(vals[i0]).lerp(Vec3::from_array(vals[i1]), u)
        }
        ParsedGltfInterpolation::CubicSpline => {
            let v0 = Vec3::from_array(vals[i0 * 3 + 1]);
            if i0 == i1 {
                return v0;
            }
            let b0 = Vec3::from_array(vals[i0 * 3 + 2]);
            let a1 = Vec3::from_array(vals[i1 * 3]);
            let v1 = Vec3::from_array(vals[i1 * 3 + 1]);
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            v0 * h00 + b0 * (dt * h10) + v1 * h01 + a1 * (dt * h11)
        }
    }
}

fn sample_quat_track(
    vals: &[[f32; 4]],
    interp: ParsedGltfInterpolation,
    i0: usize,
    i1: usize,
    u: f32,
    dt: f32,
) -> Quat {
    let to_q = |a: [f32; 4]| {
        let q = Quat::from_xyzw(a[0], a[1], a[2], a[3]);
        if q.length_squared() > 1e-12 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
    };
    match interp {
        ParsedGltfInterpolation::Step => to_q(vals[i0]),
        ParsedGltfInterpolation::Linear => {
            let q0 = to_q(vals[i0]);
            let mut q1 = to_q(vals[i1]);
            if q0.dot(q1) < 0.0 {
                q1 = -q1;
            }
            q0.slerp(q1, u).normalize()
        }
        ParsedGltfInterpolation::CubicSpline => {
            let v0 = Vec4::from_array(vals[i0 * 3 + 1]);
            if i0 == i1 {
                return to_q(v0.to_array());
            }
            let b0 = Vec4::from_array(vals[i0 * 3 + 2]);
            let a1 = Vec4::from_array(vals[i1 * 3]);
            let v1 = Vec4::from_array(vals[i1 * 3 + 1]);
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            let res = v0 * h00 + b0 * (dt * h10) + v1 * h01 + a1 * (dt * h11);
            to_q(res.to_array())
        }
    }
}

/// Evaluate multi-clip blend tree for a rig and return per-node blended local `Transform`s.
pub fn evaluate_rig_blend_tree(rig: &LiveSkinnedRig) -> BTreeMap<usize, Transform> {
    let mut out = rig.node_base_transforms.clone();

    if !rig.active_clips.is_empty() {
        // Accumulate weighted translation, rotation (shortest-arc hemisphere), and scale per node.
        struct Accum {
            t_sum: Vec3,
            t_w: f32,
            r_ref: Option<Quat>,
            r_sum: Vec4,
            r_w: f32,
            s_sum: Vec3,
            s_w: f32,
        }
        let mut accums: BTreeMap<usize, Accum> = BTreeMap::new();

        for layer in &rig.active_clips {
            let w = layer.current_weight.clamp(0.0, 1.0);
            if w <= 1e-5 {
                continue;
            }
            let Some(anim) = rig.animations.get(layer.clip_index) else {
                continue;
            };
            for ch in &anim.channels {
                let (t, r, s) = evaluate_channel(ch, layer.time);
                let entry = accums.entry(ch.target_node).or_insert(Accum {
                    t_sum: Vec3::ZERO,
                    t_w: 0.0,
                    r_ref: None,
                    r_sum: Vec4::ZERO,
                    r_w: 0.0,
                    s_sum: Vec3::ZERO,
                    s_w: 0.0,
                });
                if let Some(tv) = t {
                    entry.t_sum += tv * w;
                    entry.t_w += w;
                }
                if let Some(mut rv) = r {
                    if let Some(r_ref) = entry.r_ref {
                        if r_ref.dot(rv) < 0.0 {
                            rv = -rv;
                        }
                    } else {
                        entry.r_ref = Some(rv);
                    }
                    entry.r_sum += Vec4::new(rv.x, rv.y, rv.z, rv.w) * w;
                    entry.r_w += w;
                }
                if let Some(sv) = s {
                    entry.s_sum += sv * w;
                    entry.s_w += w;
                }
            }
        }

        for (node_idx, acc) in accums {
            let Some(base) = rig.node_base_transforms.get(&node_idx).copied() else {
                continue;
            };
            let mut tf = base;
            if acc.t_w > 1e-5 {
                let blended = acc.t_sum / acc.t_w;
                tf.translation = base.translation.lerp(blended, acc.t_w.clamp(0.0, 1.0));
            }
            if acc.r_w > 1e-5 {
                let q = Quat::from_xyzw(acc.r_sum.x, acc.r_sum.y, acc.r_sum.z, acc.r_sum.w);
                if q.length_squared() > 1e-12 {
                    let blended = q.normalize();
                    tf.rotation = base
                        .rotation
                        .slerp(blended, acc.r_w.clamp(0.0, 1.0))
                        .normalize();
                }
            }
            if acc.s_w > 1e-5 {
                let blended = acc.s_sum / acc.s_w;
                tf.scale = base.scale.lerp(blended, acc.s_w.clamp(0.0, 1.0));
            }
            out.insert(node_idx, tf);
        }
    }

    // Apply per-joint procedural overrides on top of blended (or base) poses.
    for (&node_idx, ov) in &rig.joint_overrides {
        if let Some(tf) = out.get_mut(&node_idx) {
            let w = ov.weight.clamp(0.0, 1.0);
            if w > 1e-5 {
                let delta_q = Quat::from_euler(
                    EulerRot::XYZ,
                    ov.rot_euler_deg[0].to_radians(),
                    ov.rot_euler_deg[1].to_radians(),
                    ov.rot_euler_deg[2].to_radians(),
                )
                .normalize();
                let target_q = (tf.rotation * delta_q).normalize();
                tf.rotation = tf.rotation.slerp(target_q, w).normalize();
                tf.translation += Vec3::from_array(ov.pos_offset) * w;
            }
        }
    }

    out
}

/// Analytical 2-bone IK solver (law-of-cosines + pole-vector bend plane).
/// Returns `(new_mid, new_end)` in the same coordinate space as the inputs,
/// guaranteed finite and preserving exact segment lengths `|mid - root|` and `|end - mid|`.
pub fn solve_two_bone_ik(
    root: Vec3,
    mid: Vec3,
    end: Vec3,
    target: Vec3,
    pole: Option<Vec3>,
) -> (Vec3, Vec3) {
    if !root.is_finite() || !mid.is_finite() || !end.is_finite() || !target.is_finite() {
        return (mid, end);
    }
    let l1 = (mid - root).length();
    let l2 = (end - mid).length();
    if l1 <= 1e-5 || l2 <= 1e-5 {
        return (mid, end);
    }

    let to_target = target - root;
    let dist = to_target.length();
    let dir = if dist > 1e-5 {
        to_target / dist
    } else {
        (mid - root).normalize_or(Vec3::Y)
    };

    let min_reach = (l1 - l2).abs() + 1e-4;
    let max_reach = (l1 + l2 - 1e-4).max(min_reach);
    let d = dist.clamp(min_reach, max_reach);

    // Determine bend direction orthogonal to `dir`.
    let raw_bend = if let Some(p) = pole.filter(|p| p.is_finite()) {
        let to_pole = p - root;
        to_pole - dir * to_pole.dot(dir)
    } else {
        let cur = mid - root;
        cur - dir * cur.dot(dir)
    };
    let bend_dir = if raw_bend.length_squared() > 1e-8 {
        raw_bend.normalize()
    } else {
        dir.any_orthonormal_vector()
    };

    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    let new_mid = root + dir * (l1 * cos_a) + bend_dir * (l1 * sin_a);
    let clamped_target = root + dir * d;
    let mid_to_end_dir = (clamped_target - new_mid).normalize_or(dir);
    let new_end = new_mid + mid_to_end_dir * l2;
    (new_mid, new_end)
}

/// Iterative FABRIK IK solver preserving exact segment lengths and returning
/// finite world-space joint positions from root (`[0]`) to end-effector (`[n-1]`).
pub fn solve_fabrik_ik(
    positions: &[Vec3],
    target: Vec3,
    pole: Option<Vec3>,
    iterations: u32,
) -> Vec<Vec3> {
    let n = positions.len();
    if n < 2 || !target.is_finite() || !positions.iter().all(|p| p.is_finite()) {
        return positions.to_vec();
    }
    let lengths: Vec<f32> = (0..n - 1)
        .map(|i| (positions[i + 1] - positions[i]).length())
        .collect();
    let total_len: f32 = lengths.iter().sum();
    if total_len <= 1e-5 {
        return positions.to_vec();
    }

    let root = positions[0];
    let mut pts = positions.to_vec();
    let dist = (target - root).length();

    if dist >= total_len - 1e-4 {
        let dir = if dist > 1e-5 {
            (target - root) / dist
        } else {
            (positions[n - 1] - root).normalize_or(Vec3::Y)
        };
        pts[0] = root;
        for i in 0..n - 1 {
            pts[i + 1] = pts[i] + dir * lengths[i];
        }
        return pts;
    }

    // Seed the bend plane toward `pole` once before iterating so FABRIK prefers
    // the pole hemisphere without fighting convergence on later iterations.
    if n >= 3 {
        if let Some(p) = pole.filter(|p| p.is_finite()) {
            let axis = (target - root).normalize_or(Vec3::Y);
            let to_pole = (p - root) - axis * (p - root).dot(axis);
            if to_pole.length_squared() > 1e-8 {
                let pole_dir = to_pole.normalize();
                for i in 1..n - 1 {
                    pts[i] += pole_dir * (lengths[i - 1] * 0.25);
                }
            }
        }
    }

    let iters = iterations.clamp(1, 12);
    for _ in 0..iters {
        if (pts[n - 1] - target).length() < 1e-3 {
            break;
        }
        // Backward reaching pass: pin end-effector to target.
        pts[n - 1] = target;
        for i in (0..n - 1).rev() {
            let len = lengths[i];
            if len <= 1e-6 {
                pts[i] = pts[i + 1];
                continue;
            }
            let dir = (pts[i] - pts[i + 1]).normalize_or(Vec3::Y);
            pts[i] = pts[i + 1] + dir * len;
        }
        // Forward reaching pass: pin root back to origin.
        pts[0] = root;
        for i in 0..n - 1 {
            let len = lengths[i];
            if len <= 1e-6 {
                pts[i + 1] = pts[i];
                continue;
            }
            let dir = (pts[i + 1] - pts[i]).normalize_or(Vec3::Y);
            pts[i + 1] = pts[i] + dir * len;
        }
    }
    pts
}

/// Convert a solved world-space joint chain back into world-space rotation deltas
/// applied sequentially from root (`0`) to `n-2`.
fn chain_world_deltas(orig: &[Vec3], solved: &[Vec3]) -> Vec<Quat> {
    let n = orig.len().min(solved.len());
    if n < 2 {
        return Vec::new();
    }
    let mut deltas = Vec::with_capacity(n - 1);
    let mut accum_rot = Quat::IDENTITY;
    for i in 0..n - 1 {
        let orig_seg = accum_rot * (orig[i + 1] - orig[i]);
        let new_seg = solved[i + 1] - solved[i];
        let delta = if orig_seg.length_squared() > 1e-10 && new_seg.length_squared() > 1e-10 {
            Quat::from_rotation_arc(orig_seg.normalize(), new_seg.normalize())
        } else {
            Quat::IDENTITY
        };
        deltas.push(delta);
        accum_rot = (delta * accum_rot).normalize();
    }
    deltas
}

fn default_limb_bones(limb: IkLimb) -> &'static [&'static str] {
    match limb {
        IkLimb::LeftArm => &["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"],
        IkLimb::RightArm => &["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"],
        IkLimb::LeftLeg => &["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"],
        IkLimb::RightLeg => &["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"],
        IkLimb::HeadLook => &["Bip01 Neck1", "Bip01 Head"],
        IkLimb::CustomChain => &[],
    }
}

fn ragdoll_group_bones(group: RagdollBoneGroup) -> &'static [(&'static str, f32)] {
    match group {
        RagdollBoneGroup::UpperBody => &[
            ("Bip01 Spine", 0.35),
            ("Bip01 Spine1", 0.55),
            ("Bip01 Spine2", 0.75),
            ("Bip01 Neck1", 0.85),
            ("Bip01 Head", 1.0),
            ("Bip01 L UpperArm", 0.5),
            ("Bip01 R UpperArm", 0.5),
        ],
        RagdollBoneGroup::Head => &[("Bip01 Neck1", 0.55), ("Bip01 Head", 1.0)],
        RagdollBoneGroup::LeftArm => &[
            ("Bip01 L UpperArm", 0.7),
            ("Bip01 L Forearm", 0.9),
            ("Bip01 L Hand", 0.6),
        ],
        RagdollBoneGroup::RightArm => &[
            ("Bip01 R UpperArm", 0.7),
            ("Bip01 R Forearm", 0.9),
            ("Bip01 R Hand", 0.6),
        ],
        RagdollBoneGroup::Torso => &[
            ("Bip01 Spine", 0.4),
            ("Bip01 Spine1", 0.75),
            ("Bip01 Spine2", 1.0),
        ],
        RagdollBoneGroup::FullBody => &[
            ("Bip01 Pelvis", 0.25),
            ("Bip01 Spine", 0.45),
            ("Bip01 Spine1", 0.65),
            ("Bip01 Spine2", 0.85),
            ("Bip01 Head", 1.0),
            ("Bip01 L UpperArm", 0.5),
            ("Bip01 R UpperArm", 0.5),
            ("Bip01 L Thigh", 0.35),
            ("Bip01 R Thigh", 0.35),
        ],
    }
}

type LivingActorRigQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ActorRig),
    (With<LiveSkeleton>, Without<DrawOnly>, Without<Corpse>),
>;

fn resolve_actor_entity(
    actor_ref: u32,
    p2c: Option<&Phase2cBridge>,
    rigs: &LivingActorRigQuery,
    player: Option<&PlayerBody>,
    skeletons: &Query<(), (With<LiveSkeleton>, Without<Corpse>)>,
) -> Option<Entity> {
    let resolved = p2c.map_or(actor_ref, |b| b.resolve_world_ref(actor_ref));
    if resolved == PLAYER_REF {
        return player
            .and_then(PlayerBody::third_person_root)
            .filter(|&root| skeletons.contains(root));
    }
    rigs.iter()
        .find(|(_, rig)| rig.reference == resolved)
        .map(|(e, _)| e)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn drain_anim_ik_ops(
    mut commands: Commands,
    bridge: Option<Res<Phase3eBridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    (scene, p4b, mut phys): (
        Option<Res<nvf_play::codemod_p3b::Phase3bBridge>>,
        Option<Res<nvf_play::codemod_p4b::Phase4bBridge>>,
        Option<ResMut<nvf_play::phys::PhysState>>,
    ),
    mut runtime: ResMut<AnimIkRuntime>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    (mut pbr_materials, mut asset_cache): (
        Option<ResMut<Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>>,
        Option<ResMut<crate::codemod_gltf_pbr::CodemodAssetCache>>,
    ),
    mut transforms: Query<&mut Transform>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    for op in bridge.drain_engine_ops() {
        match op {
            Phase3eEngineOp::SpawnSkinnedRig { owner, token, spec } => {
                let Some(b2a) = p2a.as_deref() else {
                    warn!("codemod[anim-ik]: Phase2aBridge missing for {}", spec.asset_path);
                    bridge.report_finished_handle(owner, token);
                    continue;
                };
                let root_tf = game_transform_to_bevy(spec.pos, spec.rot, spec.scale);
                match load_and_spawn_gltf_skinned(
                    &mut commands,
                    b2a,
                    &owner.mod_id,
                    &spec.asset_path,
                    None,
                    root_tf,
                    Visibility::Visible,
                    asset_cache.as_deref_mut(),
                    &mut meshes,
                    &mut materials,
                    pbr_materials.as_deref_mut(),
                    &mut images,
                    &mut inverse_bindposes,
                ) {
                    Ok(spawned) => {
                        let mut live = LiveSkinnedRig {
                            owner: owner.clone(),
                            root: spawned.root,
                            root_transform: root_tf,
                            node_entities: spawned.node_entities,
                            node_base_transforms: spawned.node_base_transforms,
                            node_parents: spawned.node_parents,
                            named_nodes: spawned.named_nodes,
                            animations: spawned.animations,
                            active_clips: Vec::new(),
                            joint_overrides: BTreeMap::new(),
                            morphs: spawned.morphs,
                            vats_ref_id: None,
                        };
                        if let Some(clip) = &spec.initial_clip {
                            live.play_clip(clip, 1.0, spec.speed, spec.looping, 0.0);
                        }
                        if let Some(scene) = scene.as_deref() {
                            scene.rig_ready(
                                &owner,
                                token,
                                spec.pos,
                                live.morphs
                                    .iter()
                                    .flat_map(|m| m.spec.names.iter().cloned())
                                    .collect(),
                            );
                        }
                        let ref_id = RIG_VATS_REF_BASE.wrapping_add(runtime.next_rig_ref_seq);
                        runtime.next_rig_ref_seq = runtime.next_rig_ref_seq.wrapping_add(1);
                        live.vats_ref_id = Some(ref_id);
                        if let Some(prev) = runtime.rigs.insert((owner, token), live) {
                            commands.entity(prev.root).try_despawn();
                            if let (Some(old_id), Some(phys)) = (prev.vats_ref_id, phys.as_deref_mut()) {
                                phys.world.remove_ref(old_id);
                            }
                        }
                        if let Some(phys) = phys.as_deref_mut() {
                            let (verts, indices) = rig_collider_box(spec.pos, spec.scale);
                            phys.world.add_static_trimesh(ref_id, &verts, &indices);
                            phys.world.update_queries();
                        }
                        if let Some(p4b) = p4b.as_deref() {
                            p4b.bind_rig_ref(token, ref_id);
                            p4b.update_bound_object_pose(ref_id, spec.pos);
                        }
                    }
                    Err(e) => {
                        warn!(
                            "codemod[anim-ik]: failed to load skinned glTF {} for mod {}: {e}",
                            spec.asset_path, owner.mod_id
                        );
                        bridge.report_finished_handle(owner, token);
                    }
                }
            }
            Phase3eEngineOp::SetRigTransform {
                owner,
                token,
                pos,
                rot,
                scale,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    let tf = game_transform_to_bevy(pos, rot, scale);
                    rig.root_transform = tf;
                    if let Ok(mut root_tf) = transforms.get_mut(rig.root) {
                        *root_tf = tf;
                    } else {
                        commands.entity(rig.root).insert(tf);
                    }
                    if let Some(ref_id) = rig.vats_ref_id {
                        if let Some(p4b) = p4b.as_deref() {
                            p4b.update_bound_object_pose(ref_id, pos);
                        }
                        if let Some(phys) = phys.as_deref_mut() {
                            phys.world.remove_ref(ref_id);
                            let (verts, indices) = rig_collider_box(pos, scale);
                            phys.world.add_static_trimesh(ref_id, &verts, &indices);
                            phys.world.update_queries();
                        }
                    }
                }
            }
            Phase3eEngineOp::PlayRigClip {
                owner,
                token,
                clip_name,
                weight,
                speed,
                looping,
                blend_secs,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    rig.play_clip(&clip_name, weight, speed, looping, blend_secs);
                }
            }
            Phase3eEngineOp::StopRigClip {
                owner,
                token,
                clip_name,
                blend_out_secs,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    rig.stop_clip(&clip_name, blend_out_secs);
                }
            }
            Phase3eEngineOp::SetRigJointOverride {
                owner,
                token,
                joint_name,
                rot_euler_deg,
                pos_offset,
                weight,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    if let Some(node_idx) = rig.find_node_index(&joint_name) {
                        rig.joint_overrides.insert(
                            node_idx,
                            RigJointOverride {
                                rot_euler_deg,
                                pos_offset,
                                weight,
                            },
                        );
                    }
                }
            }
            Phase3eEngineOp::ClearRigJointOverride {
                owner,
                token,
                joint_name,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    if let Some(node_idx) = rig.find_node_index(&joint_name) {
                        rig.joint_overrides.remove(&node_idx);
                    }
                }
            }
            Phase3eEngineOp::DestroySkinnedRig { owner, token } => {
                if let Some(rig) = runtime.rigs.remove(&(owner, token)) {
                    commands.entity(rig.root).try_despawn();
                    if let (Some(ref_id), Some(phys)) = (rig.vats_ref_id, phys.as_deref_mut()) {
                        phys.world.remove_ref(ref_id);
                    }
                }
                if let Some(p4b) = p4b.as_deref() {
                    p4b.unbind_rig_ref(token);
                }
            }
            Phase3eEngineOp::ImpulseActiveRagdoll {
                actor,
                bone_group,
                impulse,
                duration_secs,
                ..
            } => {
                let resolved = p2c.as_deref().map_or(actor, |b| b.resolve_world_ref(actor));
                runtime
                    .springs
                    .entry((resolved, bone_group))
                    .or_default()
                    .apply_impulse(Vec3::from_array(impulse), duration_secs);
            }
            Phase3eEngineOp::IkLayersChanged | Phase3eEngineOp::RagdollLayersChanged => {}
            Phase3eEngineOp::RetireOwner { owner } => {
                let to_remove: Vec<(OwnerScope, HandleToken)> = runtime
                    .rigs
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for key in to_remove {
                    if let Some(rig) = runtime.rigs.remove(&key) {
                        commands.entity(rig.root).try_despawn();
                        if let (Some(ref_id), Some(phys)) = (rig.vats_ref_id, phys.as_deref_mut()) {
                            phys.world.remove_ref(ref_id);
                        }
                    }
                    if let Some(p4b) = p4b.as_deref() {
                        p4b.unbind_rig_ref(key.1);
                    }
                }
                let mod_key = format!("{ANIM_IK_OVERRIDE_PREFIX}{}", owner.mod_id);
                runtime.retired_override_mods.push(mod_key);
            }
        }
    }
}

fn compute_rig_node_world(
    rig: &LiveSkinnedRig,
    local_poses: &BTreeMap<usize, Transform>,
    node_idx: usize,
) -> Transform {
    let mut chain = Vec::new();
    let mut cur = Some(node_idx);
    while let Some(idx) = cur {
        chain.push(idx);
        cur = rig.node_parents.get(&idx).copied().flatten();
        if chain.len() > 64 {
            break;
        }
    }
    let mut tf = rig.root_transform;
    for idx in chain.into_iter().rev() {
        let local = local_poses
            .get(&idx)
            .or_else(|| rig.node_base_transforms.get(&idx))
            .copied()
            .unwrap_or(Transform::IDENTITY);
        tf = tf * local;
    }
    tf
}

fn apply_ik_to_rig(
    rig: &LiveSkinnedRig,
    layer: &ActiveIkLayer,
    local_poses: &mut BTreeMap<usize, Transform>,
) {
    let bone_names: Vec<&str> = if !layer.spec.chain_bones.is_empty() {
        layer.spec.chain_bones.iter().map(String::as_str).collect()
    } else {
        default_limb_bones(layer.spec.limb).to_vec()
    };
    let node_chain: Vec<usize> = bone_names
        .iter()
        .filter_map(|name| rig.find_node_index(name))
        .collect();
    if node_chain.len() < 2 {
        return;
    }
    let world_tfs: Vec<Transform> = node_chain
        .iter()
        .map(|&idx| compute_rig_node_world(rig, local_poses, idx))
        .collect();
    let orig_pos: Vec<Vec3> = world_tfs.iter().map(|t| t.translation).collect();
    let target_bevy = nvf_play::space::to_bevy(layer.spec.target_pos);
    let pole_bevy = layer.spec.pole_vec.map(nvf_play::space::to_bevy);
    let weight = layer.spec.weight.clamp(0.0, 1.0);
    if weight <= 1e-5 {
        return;
    }

    let solved_pos: Vec<Vec3> = match layer.spec.solver {
        IkSolver::TwoBone if orig_pos.len() >= 3 => {
            let (new_mid, new_end) =
                solve_two_bone_ik(orig_pos[0], orig_pos[1], orig_pos[2], target_bevy, pole_bevy);
            vec![orig_pos[0], new_mid, new_end]
        }
        _ => solve_fabrik_ik(&orig_pos, target_bevy, pole_bevy, layer.spec.iterations),
    };

    let deltas = chain_world_deltas(&orig_pos, &solved_pos);
    let mut accum_world_rot = Quat::IDENTITY;
    for (i, &delta_world) in deltas.iter().enumerate() {
        let node_idx = node_chain[i];
        if let Some(tf) = local_poses.get_mut(&node_idx) {
            let base_local_rot = tf.rotation;
            let base_parent_world_rot =
                (world_tfs[i].rotation * base_local_rot.inverse()).normalize();
            let parent_world_rot = (accum_world_rot * base_parent_world_rot).normalize();
            let local_delta =
                (parent_world_rot.inverse() * delta_world * parent_world_rot).normalize();
            let target_rot = (local_delta * base_local_rot).normalize();
            tf.rotation = base_local_rot.slerp(target_rot, weight).normalize();
        }
        accum_world_rot = (delta_world * accum_world_rot).normalize();
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct RigScene<'w, 's> {
    scene: Option<Res<'w, nvf_play::codemod_p3b::Phase3bBridge>>,
    phys: Option<ResMut<'w, nvf_play::phys::PhysState>>,
    faces: Query<'w, 's, &'static mut bevy::mesh::morph::MeshMorphWeights>,
}

fn advance_skinned_rigs_and_springs(
    time: Res<Time>,
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    mut pushes: MessageReader<ActorPush>,
    mut runtime: ResMut<AnimIkRuntime>,
    mut transforms: Query<&mut Transform>,
    RigScene { scene, mut phys, mut faces }: RigScene,
) {
    let dt = time.delta_secs();
    let Some(bridge) = bridge else {
        return;
    };

    // 1. Advance active ragdoll springs from combat ActorPush events + configured layers.
    let ragdoll_layers = bridge.active_ragdoll_layers();
    if !ragdoll_layers.is_empty() {
        let push_events: Vec<ActorPush> = pushes.read().cloned().collect();
        for ev in &push_events {
            for layer in &ragdoll_layers {
                let resolved = p2c
                    .as_deref()
                    .map_or(layer.spec.actor, |b| b.resolve_world_ref(layer.spec.actor));
                if resolved == ev.form_id {
                    runtime
                        .springs
                        .entry((resolved, layer.spec.bone_group))
                        .or_default()
                        .apply_impulse(Vec3::from_array(ev.dv), 0.75);
                }
            }
        }
        // Step every active spring using the highest-precedence layer's stiffness/damping.
        let mut params_by_key: HashMap<(u32, RagdollBoneGroup), (f32, f32, f32)> = HashMap::new();
        for layer in &ragdoll_layers {
            let resolved = p2c
                .as_deref()
                .map_or(layer.spec.actor, |b| b.resolve_world_ref(layer.spec.actor));
            params_by_key.insert(
                (resolved, layer.spec.bone_group),
                (
                    layer.spec.stiffness,
                    layer.spec.damping,
                    layer.spec.max_angle_deg,
                ),
            );
        }
        for (key, spring) in &mut runtime.springs {
            if let Some(&(stiffness, damping, max_angle_deg)) = params_by_key.get(key) {
                spring.step(dt, stiffness, damping, max_angle_deg);
            } else {
                spring.step(dt, 40.0, 8.0, 45.0);
            }
        }
        runtime.springs.retain(|_, s| !s.is_at_rest());
    } else {
        // Drain pushes so reader stays current.
        let _ = pushes.read().count();
        runtime.springs.clear();
    }

    if runtime.rigs.is_empty() {
        return;
    }

    // 2. Advance skinned rig clip blend trees and evaluate Rig-targeted IK in the same frame.
    let ik_layers = bridge.active_ik_layers();
    for ((owner, token), rig) in &mut runtime.rigs {
        if let Some(scene) = scene.as_deref() {
            let old = nvf_play::space::to_game(rig.root_transform.translation);
            let pos = scene.advance_rig(owner, *token, old, dt, phys.as_deref_mut());
            if pos != old {
                rig.root_transform.translation = nvf_play::space::to_bevy(pos);
            }
        }
        for layer in &mut rig.active_clips {
            let dur = rig
                .animations
                .get(layer.clip_index)
                .map_or(0.0, |a| a.duration);
            if dur > 1e-5 {
                layer.time += dt * layer.speed;
                if layer.looping {
                    layer.time = layer.time.rem_euclid(dur);
                } else {
                    layer.time = layer.time.min(dur);
                }
            }
            if layer.blend_rate.is_finite() {
                let delta = layer.blend_rate * dt;
                if layer.current_weight < layer.target_weight {
                    layer.current_weight = (layer.current_weight + delta).min(layer.target_weight);
                } else if layer.current_weight > layer.target_weight {
                    layer.current_weight = (layer.current_weight - delta).max(layer.target_weight);
                }
            } else {
                layer.current_weight = layer.target_weight;
            }
        }
        rig.active_clips
            .retain(|c| !(c.stopping && c.current_weight <= 1e-4));

        for binding in &rig.morphs {
            let Ok(mut weights) = faces.get_mut(binding.entity) else {
                continue;
            };
            let bevy::mesh::morph::MeshMorphWeights::Value { weights } = &mut *weights else {
                continue;
            };
            weights.copy_from_slice(&binding.spec.defaults);
            for layer in &rig.active_clips {
                let Some(clip) = rig.animations.get(layer.clip_index) else {
                    continue;
                };
                for ch in clip
                    .channels
                    .iter()
                    .filter(|ch| ch.target_node == binding.node)
                {
                    blend_morph_channel(weights, ch, layer.time, layer.current_weight);
                }
            }
            if let Some(scene) = scene.as_deref() {
                scene.mix_face(owner, *token, &binding.spec.names, weights);
            }
        }
        let mut local_poses = evaluate_rig_blend_tree(rig);

        for ik in &ik_layers {
            if ik.owner == *owner && ik.spec.subject == IkSubject::Rig(*token) {
                apply_ik_to_rig(rig, ik, &mut local_poses);
            }
        }

        if let Ok(mut root_tf) = transforms.get_mut(rig.root) {
            root_tf.set_if_neq(rig.root_transform);
        }

        for (node_idx, tf) in local_poses {
            if let Some(&ent) = rig.node_entities.get(&node_idx) {
                if let Ok(mut cur) = transforms.get_mut(ent) {
                    cur.set_if_neq(tf);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_anim_ik_actors(
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    mut runtime: ResMut<AnimIkRuntime>,
    rigs: LivingActorRigQuery,
    player: Option<Res<PlayerBody>>,
    skeletons: Query<(), (With<LiveSkeleton>, Without<Corpse>)>,
    mut overrides: ResMut<BoneOverrides>,
) {
    let retired = std::mem::take(&mut runtime.retired_override_mods);
    for retired_mod in retired {
        overrides.clear_mod(&retired_mod);
        runtime.active_override_mods.remove(&retired_mod);
    }

    let Some(bridge) = bridge else {
        return;
    };
    if !bridge.has_active_layers() {
        for mod_key in runtime.active_override_mods.drain() {
            overrides.clear_mod(&mod_key);
        }
        runtime.tracked_actors.clear();
        return;
    }

    let mut needed_actors = HashSet::new();
    for layer in bridge.active_ik_layers() {
        if let IkSubject::Actor(actor_ref) = layer.spec.subject {
            if let Some(root) = resolve_actor_entity(
                actor_ref,
                p2c.as_deref(),
                &rigs,
                player.as_deref(),
                &skeletons,
            ) {
                needed_actors.insert(root);
            }
        }
    }
    for layer in bridge.active_ragdoll_layers() {
        if let Some(root) = resolve_actor_entity(
            layer.spec.actor,
            p2c.as_deref(),
            &rigs,
            player.as_deref(),
            &skeletons,
        ) {
            needed_actors.insert(root);
        }
    }

    for &root in &needed_actors {
        overrides.track_actor(root);
    }
    runtime.tracked_actors = needed_actors;
}

#[allow(clippy::too_many_arguments)]
fn apply_anim_ik_actor_overrides(
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    mut runtime: ResMut<AnimIkRuntime>,
    rigs: LivingActorRigQuery,
    player: Option<Res<PlayerBody>>,
    live_skels: Query<&LiveSkeleton, Without<Corpse>>,
    skeletons_flag: Query<(), (With<LiveSkeleton>, Without<Corpse>)>,
    mut overrides: ResMut<BoneOverrides>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    let ik_layers = bridge.active_ik_layers();
    let ragdoll_layers = bridge.active_ragdoll_layers();

    // Clear previous frame's anim_ik overrides so removed layers revert 100% cleanly.
    for mod_key in runtime.active_override_mods.drain() {
        overrides.clear_mod(&mod_key);
    }

    if ik_layers.is_empty() && ragdoll_layers.is_empty() {
        return;
    }

    // Frame-local staging map so overlapping same-mod IK and active ragdoll layers
    // compose cleanly on shared bones instead of clobbering each other.
    let mut staged: HashMap<(String, Entity, u32), Transform> = HashMap::new();

    // 1. Apply actor-targeted procedural IK layers.
    for layer in &ik_layers {
        let IkSubject::Actor(actor_ref) = layer.spec.subject else {
            continue;
        };
        let Some(root) = resolve_actor_entity(
            actor_ref,
            p2c.as_deref(),
            &rigs,
            player.as_deref(),
            &skeletons_flag,
        ) else {
            continue;
        };
        let Ok(skel) = live_skels.get(root) else {
            continue;
        };
        let bone_names: Vec<&str> = if !layer.spec.chain_bones.is_empty() {
            layer.spec.chain_bones.iter().map(String::as_str).collect()
        } else {
            default_limb_bones(layer.spec.limb).to_vec()
        };
        let bone_indices: Vec<u32> = bone_names
            .iter()
            .filter_map(|name| find_live_bone_index(skel, name))
            .collect();
        if bone_indices.len() < 2 {
            continue;
        }
        let mut world_tfs = Vec::with_capacity(bone_indices.len());
        let mut valid = true;
        for &idx in &bone_indices {
            if let Some(tf) = overrides.world_transform(root, idx) {
                world_tfs.push(tf);
            } else {
                valid = false;
                break;
            }
        }
        if !valid {
            continue;
        }
        let orig_pos: Vec<Vec3> = world_tfs.iter().map(|t| t.translation).collect();
        let target_bevy = nvf_play::space::to_bevy(layer.spec.target_pos);
        let pole_bevy = layer.spec.pole_vec.map(nvf_play::space::to_bevy);
        let weight = layer.spec.weight.clamp(0.0, 1.0);
        if weight <= 1e-5 {
            continue;
        }

        let solved_pos: Vec<Vec3> = match layer.spec.solver {
            IkSolver::TwoBone if orig_pos.len() >= 3 => {
                let (new_mid, new_end) = solve_two_bone_ik(
                    orig_pos[0],
                    orig_pos[1],
                    orig_pos[2],
                    target_bevy,
                    pole_bevy,
                );
                vec![orig_pos[0], new_mid, new_end]
            }
            _ => solve_fabrik_ik(&orig_pos, target_bevy, pole_bevy, layer.spec.iterations),
        };

        let deltas = chain_world_deltas(&orig_pos, &solved_pos);
        let mod_key = format!("{ANIM_IK_OVERRIDE_PREFIX}{}", layer.owner.mod_id);
        runtime.active_override_mods.insert(mod_key.clone());

        let mut accum_world_rot = Quat::IDENTITY;
        for (i, &delta_world) in deltas.iter().enumerate() {
            let bone_idx = bone_indices[i];
            let Some(base_local_tf) = overrides.local_transform(root, bone_idx) else {
                accum_world_rot = (delta_world * accum_world_rot).normalize();
                continue;
            };
            let key = (mod_key.clone(), root, bone_idx);
            let mut local_tf = staged.get(&key).copied().unwrap_or(base_local_tf);
            let base_parent_world_rot =
                (world_tfs[i].rotation * base_local_tf.rotation.inverse()).normalize();
            let parent_world_rot = (accum_world_rot * base_parent_world_rot).normalize();
            let local_delta =
                (parent_world_rot.inverse() * delta_world * parent_world_rot).normalize();
            let target_rot = (local_delta * local_tf.rotation).normalize();
            local_tf.rotation = local_tf.rotation.slerp(target_rot, weight).normalize();
            staged.insert(key, local_tf);
            overrides.set_local_override(&mod_key, 1000, root, bone_idx, local_tf);
            accum_world_rot = (delta_world * accum_world_rot).normalize();
        }
    }

    // 2. Apply active physics-blended ragdoll deflections on living actors.
    for layer in &ragdoll_layers {
        let resolved = p2c
            .as_deref()
            .map_or(layer.spec.actor, |b| b.resolve_world_ref(layer.spec.actor));
        let Some(spring) = runtime.springs.get(&(resolved, layer.spec.bone_group)) else {
            continue;
        };
        if spring.is_at_rest() {
            continue;
        }
        let Some(root) = resolve_actor_entity(
            layer.spec.actor,
            p2c.as_deref(),
            &rigs,
            player.as_deref(),
            &skeletons_flag,
        ) else {
            continue;
        };
        let Ok(skel) = live_skels.get(root) else {
            continue;
        };
        let deflection = spring.deflection_quat();
        let mod_key = format!("{ANIM_IK_OVERRIDE_PREFIX}{}", layer.owner.mod_id);
        runtime.active_override_mods.insert(mod_key.clone());

        for &(bone_name, bone_share) in ragdoll_group_bones(layer.spec.bone_group) {
            let Some(bone_idx) = find_live_bone_index(skel, bone_name) else {
                continue;
            };
            let key = (mod_key.clone(), root, bone_idx);
            let Some(mut local_tf) = staged
                .get(&key)
                .copied()
                .or_else(|| overrides.local_transform(root, bone_idx))
            else {
                continue;
            };
            let w = (layer.spec.blend_weight * bone_share).clamp(0.0, 1.0);
            if w <= 1e-5 {
                continue;
            }
            let target_rot = (deflection * local_tf.rotation).normalize();
            local_tf.rotation = local_tf.rotation.slerp(target_rot, w).normalize();
            staged.insert(key, local_tf);
            overrides.set_local_override(&mod_key, 1100, root, bone_idx, local_tf);
        }
    }
}

fn find_live_bone_index(skel: &LiveSkeleton, name: &str) -> Option<u32> {
    skel.bones()
        .find(|(_, b)| b.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .map(|(idx, _)| idx)
}

/// Synthetic physics collider ID window for joint-bound `anim-ik-v04` rig hit proxies.
const RIG_PROXY_COLLIDER_BASE: u32 = 0xFE7F_FC00;
const RIG_PROXY_COLLIDER_COUNT: u32 = 512;

struct RigNavLocomotion {
    owner_mod: String,
    owner_gen: fnv_codemod::modifiers::InstanceGeneration,
    goal: [f32; 3],
    speed: f32,
    max_replans: u32,
    replans_used: u32,
    nav_generation: usize,
    waypoints: Vec<[f32; 3]>,
    waypoint_idx: usize,
}

struct LiveRigProxy {
    owner_mod: String,
    owner_gen: fnv_codemod::modifiers::InstanceGeneration,
    rig: HandleToken,
    spec: fnv_codemod::phase4c_world::RigProxySpec,
    collider_id: u32,
    vats_part_registered: bool,
}

#[derive(Resource, Default)]
struct AnimIkV04Runtime {
    locomotion: BTreeMap<HandleToken, RigNavLocomotion>,
    proxies: BTreeMap<HandleToken, LiveRigProxy>,
    next_proxy_collider: u32,
}

impl AnimIkV04Runtime {
    fn alloc_proxy_collider(&mut self) -> u32 {
        let id = RIG_PROXY_COLLIDER_BASE + (self.next_proxy_collider % RIG_PROXY_COLLIDER_COUNT);
        self.next_proxy_collider = self.next_proxy_collider.wrapping_add(1);
        id
    }
}

fn rig_proxy_collider_mesh(
    center: [f32; 3],
    spec: &fnv_codemod::phase4c_world::RigProxySpec,
) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let [cx, cy, cz] = center;
    let (hx, hy, hz) = match spec.shape {
        fnv_codemod::phase4c_world::ProxyShape::BoxShape => (
            spec.half_extents[0].max(1.0),
            spec.half_extents[1].max(1.0),
            spec.half_extents[2].max(1.0),
        ),
        fnv_codemod::phase4c_world::ProxyShape::CapsuleShape => {
            let r = spec.radius.max(1.0);
            (r, r, (spec.half_height + r).max(1.0))
        }
    };
    let verts = vec![
        [cx - hx, cy - hy, cz - hz],
        [cx + hx, cy - hy, cz - hz],
        [cx + hx, cy + hy, cz - hz],
        [cx - hx, cy + hy, cz - hz],
        [cx - hx, cy - hy, cz + hz],
        [cx + hx, cy - hy, cz + hz],
        [cx + hx, cy + hy, cz + hz],
        [cx - hx, cy + hy, cz + hz],
    ];
    let indices = vec![
        [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
        [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
        [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
    ];
    (verts, indices)
}

fn plan_rig_waypoints(
    nav: Option<&crate::nav::NavState>,
    location: Option<&nvf_play::Location>,
    from: [f32; 3],
    goal: [f32; 3],
) -> Vec<[f32; 3]> {
    if let (Some(nav), Some(loc)) = (nav, location) {
        let space = match loc.interior {
            Some(cell) => fnv_nav::Space::Interior(cell),
            None => fnv_nav::Space::World(loc.world),
        };
        if let Ok(pts) = nav.find_navmesh_path(space, from, goal) {
            if !pts.is_empty() {
                return pts;
            }
        }
    }
    vec![goal]
}

fn remove_live_rig_proxy(
    token: HandleToken,
    v04: &mut AnimIkV04Runtime,
    phys: Option<&mut nvf_play::phys::PhysState>,
    p4b: Option<&nvf_play::codemod_p4b::Phase4bBridge>,
) {
    if let Some(old) = v04.proxies.remove(&token) {
        if let Some(p) = phys {
            p.world.remove_ref(old.collider_id);
        }
        if old.vats_part_registered {
            if let Some(b) = p4b {
                use fnv_codemod::phase4b::{Phase4bCommand, Phase4bHost};
                let _ = b.execute(Phase4bCommand::UnregisterVatsPart {
                    owner: OwnerScope::new(
                        fnv_codemod::modifiers::SessionEpoch::FIRST,
                        old.owner_mod,
                        old.owner_gen,
                        fnv_codemod::modifiers::TierKind::Gameplay,
                    ),
                    token,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_anim_ik_v04(
    time: Res<Time>,
    p4c: Option<Res<nvf_play::codemod_p4c_world::Phase4cWorldBridge>>,
    p4b: Option<Res<nvf_play::codemod_p4b::Phase4bBridge>>,
    nav: Option<Res<crate::nav::NavState>>,
    location: Option<Res<nvf_play::Location>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut runtime: ResMut<AnimIkRuntime>,
    mut v04: ResMut<AnimIkV04Runtime>,
    mut transforms: Query<&mut Transform>,
    global_transforms: Query<&GlobalTransform>,
) {
    let Some(p4c) = p4c else { return };
    let nav_gen = nav
        .as_deref()
        .map_or(0, |n| std::sync::Arc::as_ptr(&n.graph) as usize);

    // 1. Drain queued `AnimV04EngineOp`s.
    for op in p4c.drain_anim_ops() {
        match op {
            nvf_play::codemod_p4c_world::AnimV04EngineOp::MoveRigToNavmesh {
                owner,
                rig,
                goal,
                speed,
                max_replans,
            } => {
                let from = runtime
                    .rigs
                    .iter()
                    .find(|((_, t), _)| *t == rig)
                    .map(|(_, r)| nvf_play::space::to_game(r.root_transform.translation))
                    .unwrap_or(goal);
                let waypoints = plan_rig_waypoints(nav.as_deref(), location.as_deref(), from, goal);
                v04.locomotion.insert(
                    rig,
                    RigNavLocomotion {
                        owner_mod: owner.mod_id.to_string(),
                        owner_gen: owner.generation,
                        goal,
                        speed,
                        max_replans,
                        replans_used: 0,
                        nav_generation: nav_gen,
                        waypoints,
                        waypoint_idx: 0,
                    },
                );
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::StopRigLocomotion { rig, .. } => {
                v04.locomotion.remove(&rig);
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::AttachRigProxy {
                owner,
                rig,
                token,
                spec,
            } => {
                remove_live_rig_proxy(token, &mut v04, phys.as_deref_mut(), p4b.as_deref());
                let collider_id = v04.alloc_proxy_collider();
                let mut vats_part_registered = false;
                if spec.vats_part {
                    if let Some(b) = p4b.as_deref() {
                        use fnv_codemod::phase4b::{
                            Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget,
                        };
                        let hit_radius = match spec.shape {
                            fnv_codemod::phase4c_world::ProxyShape::BoxShape => spec.half_extents
                                [0]
                                .max(spec.half_extents[1])
                                .max(spec.half_extents[2])
                                .clamp(2.0, 256.0),
                            fnv_codemod::phase4c_world::ProxyShape::CapsuleShape => {
                                (spec.radius + spec.half_height).clamp(2.0, 256.0)
                            }
                        };
                        if b.execute(Phase4bCommand::RegisterVatsPart {
                            owner: owner.clone(),
                            token,
                            target: VatsTarget::Rig(rig),
                            spec: VatsPartSpec {
                                part_id: spec.part_id.clone(),
                                display_name: spec.display_name.clone(),
                                bone_or_node: spec.joint.clone(),
                                local_offset: spec.local_offset,
                                hit_radius,
                                hit_chance_mod: spec.hit_chance_mod,
                                damage_mult: spec.damage_mult,
                                max_hp: spec.max_hp,
                                destructible: true,
                            },
                        })
                        .is_ok()
                        {
                            vats_part_registered = true;
                        }
                    }
                }
                v04.proxies.insert(
                    token,
                    LiveRigProxy {
                        owner_mod: owner.mod_id.to_string(),
                        owner_gen: owner.generation,
                        rig,
                        spec,
                        collider_id,
                        vats_part_registered,
                    },
                );
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::RemoveRigProxy { token } => {
                remove_live_rig_proxy(token, &mut v04, phys.as_deref_mut(), p4b.as_deref());
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::RemoveRig { rig } => {
                v04.locomotion.remove(&rig);
                let matching: Vec<_> = v04
                    .proxies
                    .iter()
                    .filter_map(|(&t, p)| (p.rig == rig).then_some(t))
                    .collect();
                for t in matching {
                    remove_live_rig_proxy(t, &mut v04, phys.as_deref_mut(), p4b.as_deref());
                }
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::RetireOwner { mod_id, owner_gen } => {
                v04.locomotion
                    .retain(|_, l| !(l.owner_mod == mod_id && l.owner_gen == owner_gen));
                let matching: Vec<_> = v04
                    .proxies
                    .iter()
                    .filter_map(|(&t, p)| {
                        (p.owner_mod == mod_id && p.owner_gen == owner_gen).then_some(t)
                    })
                    .collect();
                for t in matching {
                    remove_live_rig_proxy(t, &mut v04, phys.as_deref_mut(), p4b.as_deref());
                }
            }
        }
    }

    // 2. Step generation-tagged navmesh locomotion on live rigs.
    let dt = time.delta_secs().min(0.1);
    let mut finished_rigs = Vec::new();
    for (&rig_tok, loco) in &mut v04.locomotion {
        let Some((_, rig)) = runtime.rigs.iter_mut().find(|((_, t), _)| *t == rig_tok) else {
            finished_rigs.push(rig_tok);
            continue;
        };
        let cur_game = nvf_play::space::to_game(rig.root_transform.translation);
        if nav_gen != 0 && loco.nav_generation != nav_gen && loco.replans_used < loco.max_replans {
            loco.nav_generation = nav_gen;
            loco.replans_used += 1;
            loco.waypoints =
                plan_rig_waypoints(nav.as_deref(), location.as_deref(), cur_game, loco.goal);
            loco.waypoint_idx = 0;
        }
        let Some(&target_game) = loco.waypoints.get(loco.waypoint_idx) else {
            finished_rigs.push(rig_tok);
            continue;
        };
        let dx = target_game[0] - cur_game[0];
        let dy = target_game[1] - cur_game[1];
        let dz = target_game[2] - cur_game[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        let step = loco.speed * dt;
        let next_game = if dist <= step.max(4.0) {
            loco.waypoint_idx += 1;
            if loco.waypoint_idx >= loco.waypoints.len() {
                finished_rigs.push(rig_tok);
            }
            target_game
        } else {
            let inv = step / dist;
            [cur_game[0] + dx * inv, cur_game[1] + dy * inv, cur_game[2] + dz * inv]
        };
        rig.root_transform.translation = nvf_play::space::to_bevy(next_game);
        if dx * dx + dy * dy > 1e-4 {
            let yaw = dx.atan2(dy);
            rig.root_transform.rotation = Quat::from_rotation_y(-yaw);
        }
        if let Ok(mut tf) = transforms.get_mut(rig.root) {
            *tf = rig.root_transform;
        }
        if let Some(ref_id) = rig.vats_ref_id {
            if let Some(p) = phys.as_deref_mut() {
                let (verts, indices) = rig_collider_box(next_game, rig.root_transform.scale.x);
                p.world.remove_ref(ref_id);
                p.world.add_static_trimesh(ref_id, &verts, &indices);
                p.world.update_queries();
            }
        }
    }
    for rig_tok in finished_rigs {
        v04.locomotion.remove(&rig_tok);
    }

    // 3. Sync joint-bound rig hit proxies to joint transforms + PhysWorld colliders.
    for (&tok, proxy) in &v04.proxies {
        let Some((_, rig)) = runtime.rigs.iter().find(|((_, t), _)| *t == proxy.rig) else {
            continue;
        };
        let joint_bevy = rig
            .find_node_index(&proxy.spec.joint)
            .and_then(|idx| rig.node_entities.get(&idx).copied())
            .and_then(|e| global_transforms.get(e).ok())
            .map(|gt| gt.translation())
            .unwrap_or(rig.root_transform.translation);
        let joint_game = nvf_play::space::to_game(joint_bevy);
        let world_center = [
            joint_game[0] + proxy.spec.local_offset[0],
            joint_game[1] + proxy.spec.local_offset[1],
            joint_game[2] + proxy.spec.local_offset[2],
        ];
        p4c.update_rig_proxy_world_center(tok, world_center);
        if let Some(p) = phys.as_deref_mut() {
            let (verts, tris) = rig_proxy_collider_mesh(world_center, &proxy.spec);
            p.world.remove_ref(proxy.collider_id);
            p.world.add_static_trimesh(proxy.collider_id, &verts, &tris);
            p.world.update_queries();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_ik_converges_and_preserves_bone_lengths() {
        let root = Vec3::new(0.0, 0.0, 0.0);
        let mid = Vec3::new(0.0, 10.0, 0.0);
        let end = Vec3::new(0.0, 20.0, 0.0);
        let target = Vec3::new(10.0, 10.0, 0.0);
        let pole = Some(Vec3::new(0.0, 10.0, 10.0));

        let (new_mid, new_end) = solve_two_bone_ik(root, mid, end, target, pole);
        assert!(new_mid.is_finite() && new_end.is_finite());
        assert!((new_end - target).length() < 1e-2, "end={new_end:?} target={target:?}");
        assert!(((new_mid - root).length() - 10.0).abs() < 1e-3);
        assert!(((new_end - new_mid).length() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn two_bone_ik_handles_unreachable_and_degenerate_targets_without_nan() {
        let root = Vec3::ZERO;
        let mid = Vec3::new(0.0, 5.0, 0.0);
        let end = Vec3::new(0.0, 10.0, 0.0);

        // Far unreachable target
        let (m1, e1) = solve_two_bone_ik(root, mid, end, Vec3::new(100.0, 0.0, 0.0), None);
        assert!(m1.is_finite() && e1.is_finite());
        assert!(((m1 - root).length() - 5.0).abs() < 1e-2);
        assert!(((e1 - m1).length() - 5.0).abs() < 1e-2);

        // Coincident target at root
        let (m2, e2) = solve_two_bone_ik(root, mid, end, root, None);
        assert!(m2.is_finite() && e2.is_finite());
    }

    #[test]
    fn fabrik_ik_converges_on_multi_bone_chain_and_preserves_lengths() {
        let chain = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, 15.0, 0.0),
        ];
        let target = Vec3::new(8.0, 7.0, 4.0);
        let solved = solve_fabrik_ik(&chain, target, Some(Vec3::new(0.0, 5.0, 10.0)), 12);
        assert_eq!(solved.len(), 4);
        assert!(solved.iter().all(|p| p.is_finite()));
        assert!((solved[0] - chain[0]).length() < 1e-5);
        assert!((solved[3] - target).length() < 1e-2, "end={:?}", solved[3]);
        for i in 0..3 {
            let len = (solved[i + 1] - solved[i]).length();
            assert!((len - 5.0).abs() < 1e-3, "seg {i} len={len}");
        }
    }

    #[test]
    fn multi_clip_blend_tree_normalizes_shortest_arc_quaternions() {
        let q_a = Quat::from_rotation_y(0.5);
        let q_b = -Quat::from_rotation_y(1.5); // antipodal hemisphere
        let rig = LiveSkinnedRig {
            owner: OwnerScope::new(
                fnv_codemod::modifiers::SessionEpoch(1),
                "test",
                fnv_codemod::modifiers::InstanceGeneration(1),
                fnv_codemod::modifiers::TierKind::Gameplay,
            ),
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::from([(0, Transform::IDENTITY)]),
            node_parents: BTreeMap::from([(0, None)]),
            named_nodes: BTreeMap::new(),
            animations: vec![
                ParsedGltfAnimation {
                    name: "a".into(),
                    duration: 1.0,
                    channels: vec![ParsedGltfAnimChannel {
                        target_node: 0,
                        interpolation: ParsedGltfInterpolation::Linear,
                        timestamps: vec![0.0, 1.0],
                        track: ParsedGltfAnimTrack::Rotation(vec![
                            q_a.to_array(),
                            q_a.to_array(),
                        ]),
                    }],
                },
                ParsedGltfAnimation {
                    name: "b".into(),
                    duration: 1.0,
                    channels: vec![ParsedGltfAnimChannel {
                        target_node: 0,
                        interpolation: ParsedGltfInterpolation::Linear,
                        timestamps: vec![0.0, 1.0],
                        track: ParsedGltfAnimTrack::Rotation(vec![
                            q_b.to_array(),
                            q_b.to_array(),
                        ]),
                    }],
                },
            ],
            active_clips: vec![
                RigClipLayer {
                    clip_index: 0,
                    clip_name: "a".into(),
                    time: 0.5,
                    speed: 1.0,
                    looping: true,
                    current_weight: 0.5,
                    target_weight: 0.5,
                    blend_rate: f32::INFINITY,
                    stopping: false,
                },
                RigClipLayer {
                    clip_index: 1,
                    clip_name: "b".into(),
                    time: 0.5,
                    speed: 1.0,
                    looping: true,
                    current_weight: 0.5,
                    target_weight: 0.5,
                    blend_rate: f32::INFINITY,
                    stopping: false,
                },
            ],
            joint_overrides: BTreeMap::new(),
            morphs: Vec::new(),
            vats_ref_id: None,
        };

        let poses = evaluate_rig_blend_tree(&rig);
        let blended = poses[&0].rotation;
        let expected = Quat::from_rotation_y(1.0);
        assert!(
            blended.angle_between(expected) < 1e-3,
            "blended={blended:?} expected={expected:?}"
        );
    }

    #[test]
    fn active_ragdoll_spring_excites_and_decays_smoothly_to_rest() {
        let mut spring = ActiveRagdollSpring::default();
        spring.apply_impulse(Vec3::new(300.0, 200.0, 0.0), 0.5);
        assert!(!spring.is_at_rest());

        let mut peak = 0.0_f32;
        for _ in 0..30 {
            spring.step(1.0 / 60.0, 45.0, 6.0, 40.0);
            peak = peak.max(spring.theta.length());
        }
        assert!(peak > 0.05, "expected visible deflection, got peak={peak}");
        assert!(peak <= 40.0_f32.to_radians() + 1e-3);

        for _ in 0..300 {
            spring.step(1.0 / 60.0, 45.0, 6.0, 40.0);
        }
        assert!(
            spring.theta.length() < 0.01,
            "spring should decay toward rest, got {:?}",
            spring.theta
        );
    }

    #[test]
    fn ik_3d_out_of_plane_local_rotation_composition_hits_target() {
        let owner = OwnerScope::new(
            fnv_codemod::modifiers::SessionEpoch(1),
            "test",
            fnv_codemod::modifiers::InstanceGeneration(1),
            fnv_codemod::modifiers::TierKind::Gameplay,
        );
        // 3-joint chain at Bevy world positions (0,0,0) -> (0,1,0) -> (0,2,0).
        let rig = LiveSkinnedRig {
            owner: owner.clone(),
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::from([
                (0, Transform::from_translation(Vec3::ZERO)),
                (1, Transform::from_translation(Vec3::new(0.0, 1.0, 0.0))),
                (2, Transform::from_translation(Vec3::new(0.0, 1.0, 0.0))),
            ]),
            node_parents: BTreeMap::from([(0, None), (1, Some(0)), (2, Some(1))]),
            named_nodes: BTreeMap::from([
                ("Shoulder".into(), 0),
                ("Elbow".into(), 1),
                ("Hand".into(), 2),
            ]),
            animations: Vec::new(),
            active_clips: Vec::new(),
            joint_overrides: BTreeMap::new(),
            morphs: Vec::new(),
            vats_ref_id: None,
        };

        // Target in Bevy world space: (1, 0, 1) -> in game space: to_game((1, 0, 1)) = [1, -1, 0].
        let target_bevy = Vec3::new(1.0, 0.0, 1.0);
        let target_game = nvf_play::space::to_game(target_bevy);
        let layer = ActiveIkLayer {
            owner,
            layer: fnv_codemod::modifiers::LayerName::new("reach").unwrap(),
            spec: fnv_codemod::phase3e::IkTargetSpec {
                subject: IkSubject::Rig(HandleToken::new(1).unwrap()),
                solver: IkSolver::TwoBone,
                limb: IkLimb::CustomChain,
                chain_bones: vec!["Shoulder".into(), "Elbow".into(), "Hand".into()],
                target_pos: target_game,
                pole_vec: Some(nvf_play::space::to_game(Vec3::new(0.0, 2.0, 0.5))),
                weight: 1.0,
                iterations: 6,
            },
        };

        let mut local_poses = rig.node_base_transforms.clone();
        apply_ik_to_rig(&rig, &layer, &mut local_poses);

        let end_world = compute_rig_node_world(&rig, &local_poses, 2).translation;
        assert!(
            (end_world - target_bevy).length() < 1e-2,
            "3D out-of-plane FK end={end_world:?} missed target={target_bevy:?}"
        );
    }

    #[test]
    fn joint_override_applies_when_active_clips_is_empty() {
        let mut rig = LiveSkinnedRig {
            owner: OwnerScope::new(
                fnv_codemod::modifiers::SessionEpoch(1),
                "test",
                fnv_codemod::modifiers::InstanceGeneration(1),
                fnv_codemod::modifiers::TierKind::Gameplay,
            ),
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::from([(0, Transform::IDENTITY)]),
            node_parents: BTreeMap::from([(0, None)]),
            named_nodes: BTreeMap::from([("Head".into(), 0)]),
            animations: Vec::new(),
            active_clips: Vec::new(),
            joint_overrides: BTreeMap::new(),
            morphs: Vec::new(),
            vats_ref_id: None,
        };
        rig.joint_overrides.insert(
            0,
            RigJointOverride {
                rot_euler_deg: [0.0, 90.0, 0.0],
                pos_offset: [0.0, 2.0, 0.0],
                weight: 1.0,
            },
        );

        let poses = evaluate_rig_blend_tree(&rig);
        let tf = poses[&0];
        assert!(
            (tf.translation - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-4,
            "expected pos_offset applied, got {:?}",
            tf.translation
        );
        let expected_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        assert!(
            tf.rotation.angle_between(expected_rot) < 1e-3,
            "expected 90deg Y rotation applied, got {:?}",
            tf.rotation
        );
    }
}
