// SPDX-License-Identifier: MIT OR Apache-2.0
//! Motion Creatures: an API 0.4 example (see README.md).

use std::collections::HashMap;
use std::sync::Mutex;

use nvforever_codemod::log::{self, Level};
use nvforever_codemod::types::{Quat, Vec3};
use nvforever_codemod::v02::spatial_query;
use nvforever_codemod::v04::{
    anim_assets, motion_types, physical_rig, pose_control, ActorFrameIn, AnimEvent, ActorPost, ClaimBones, ClaimSpec,
    CodeModV04, MotionOut, PoseOut,
};
use nvforever_codemod::{events, export_codemod_v04, refs, Event};

/// The player's reference.
const PLAYER: u32 = 0x14;
/// How far from the player actors are claimed, game units.
const RADIUS: f32 = 2000.0;
const MAX_ACTORS: u32 = 16;
/// Seconds between looks for new actors.
const LOOK_EVERY: f32 = 1.0;
/// The nod: radians and turns a second.
const NOD: f32 = 0.12;
const NOD_RATE: f32 = 0.5;

/// Gameplay-instance memory.
struct Gameplay {
    claimed: Vec<u32>,
    since_look: f32,
    read_clip: bool,
}

static GAMEPLAY: Mutex<Gameplay> = Mutex::new(Gameplay {
    claimed: Vec::new(),
    since_look: LOOK_EVERY,
    read_clip: false,
});

/// A vanilla clip read once through `read-game-clip`, to show the call: the
/// gecko's idle, beside its skeleton (as the engine loads it).
const GAME_CLIP: &str = "meshes/creatures/nvgecko/mtidle.kf";

fn read_game_clip_once() {
    match anim_assets::read_game_clip(GAME_CLIP) {
        Ok(clip) => {
            let keyed = clip.tracks.iter().filter(|t| !t.rotations.is_empty()).count();
            let samples = clip.tracks.iter().map(|t| t.rotations.len()).max().unwrap_or(0);
            info(&format!(
                "motion-creatures: game clip {GAME_CLIP}: {:.2} s, {} tracks ({keyed} turning), {samples} samples, {} text keys",
                clip.length,
                clip.tracks.len(),
                clip.text_keys.len()
            ));
        }
        Err(e) => info(&format!("motion-creatures: game clip {GAME_CLIP}: not read: {}", e.message)),
    }
}

/// Motion-instance memory: each skeleton's head bone (by skeleton id), and
/// each actor's skeleton.
struct Motion {
    heads: HashMap<u32, Option<u32>>,
    skeleton_of: HashMap<u32, u32>,
    /// Each actor's nod phase from this frame's prepare.
    phase: HashMap<u32, f32>,
    /// Combat events logged once each: attacks and reloads.
    said_events: Vec<&'static str>,
    said_pose: bool,
}

static MOTION: Mutex<Option<Motion>> = Mutex::new(None);

fn info(message: &str) {
    log::write(Level::Info, message);
}

fn mul(a: Quat, b: Quat) -> Quat {
    Quat {
        w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
        x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
    }
}

/// A turn of `angle` radians about the bone's own Y axis.
fn about_y(angle: f32) -> Quat {
    let (s, c) = (angle / 2.0).sin_cos();
    Quat {
        x: 0.0,
        y: s,
        z: 0.0,
        w: c,
    }
}

fn read_phase(state: &[u8]) -> f32 {
    state
        .get(0..4)
        .map_or(0.0, |b| f32::from_le_bytes(b.try_into().unwrap()))
}

/// Claim the pose of, and ask for a rig for, each actor near the player not
/// claimed yet.
fn look_for_actors() {
    let Ok(at) = refs::position(PLAYER) else {
        return;
    };
    let Ok(found) = spatial_query::actors_in_radius(at, RADIUS, MAX_ACTORS) else {
        return;
    };
    let mut gameplay = GAMEPLAY.lock().unwrap();
    for actor in found {
        if actor == PLAYER || gameplay.claimed.contains(&actor) {
            continue;
        }
        gameplay.claimed.push(actor);
        let spec = ClaimSpec {
            bones: ClaimBones::All,
            extra: Vec::new(),
            priority: 50,
            vanilla_as_input: true,
        };
        match pose_control::claim_pose(actor, &spec) {
            Ok(_) => info(&format!("motion-creatures: claimed {actor:08X}")),
            Err(e) => info(&format!("motion-creatures: {actor:08X} not claimed: {}", e.message)),
        }
        if let Err(e) = physical_rig::create_rig(actor) {
            info(&format!("motion-creatures: no rig for {actor:08X}: {}", e.message));
        }
    }
}

struct MotionCreatures;

impl CodeModV04 for MotionCreatures {
    fn init() -> Result<(), String> {
        if motion_types::in_motion_tier() {
            *MOTION.lock().unwrap() = Some(Motion {
                heads: HashMap::new(),
                skeleton_of: HashMap::new(),
                phase: HashMap::new(),
                said_events: Vec::new(),
                said_pose: false,
            });
            return Ok(());
        }
        events::subscribe(events::Filter {
            kind: events::Kind::Tick,
            subject: None,
            form: None,
        })
        .map_err(|e| e.message)
    }

    fn on_event(event: Event) {
        let Event::Tick(dt) = event else {
            return;
        };
        let look = {
            let mut gameplay = GAMEPLAY.lock().unwrap();
            gameplay.since_look += dt;
            let look = gameplay.since_look >= LOOK_EVERY;
            if look {
                gameplay.since_look = 0.0;
            }
            let first = look && !std::mem::replace(&mut gameplay.read_clip, true);
            drop(gameplay);
            if first {
                read_game_clip_once();
            }
            look
        };
        if look {
            look_for_actors();
        }
    }

    fn on_motion_prepare(dt: f32, frames: Vec<ActorFrameIn>) -> Vec<MotionOut> {
        let mut guard = MOTION.lock().unwrap();
        let Some(motion) = guard.as_mut() else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(frames.len());
        for frame in frames {
            motion.skeleton_of.insert(frame.actor, frame.skeleton_id);
            for event in &frame.events {
                let name = match event {
                    AnimEvent::Fire => "fire",
                    AnimEvent::MeleeStart => "melee-start",
                    AnimEvent::ReloadStart(_) => "reload-start",
                    _ => continue,
                };
                if !motion.said_events.contains(&name) {
                    motion.said_events.push(name);
                    info(&format!("motion-creatures: {:08X}: {name}", frame.actor));
                }
            }
            if let Some(skeleton) = &frame.skeleton {
                let head = skeleton
                    .names
                    .iter()
                    .position(|n| n.contains("Head"))
                    .map(|i| i as u32);
                motion.heads.insert(skeleton.skeleton_id, head);
                let kind = if skeleton.skeleton_path.to_ascii_lowercase().contains("creatures\\") {
                    "creature"
                } else {
                    "person"
                };
                info(&format!(
                    "motion-creatures: {kind} {:08X}: skeleton {} of {} bones, head {}",
                    frame.actor,
                    skeleton.skeleton_path,
                    skeleton.names.len(),
                    head.map_or("none".to_owned(), |h| skeleton.names[h as usize].clone())
                ));
            }
            let phase = (read_phase(&frame.state) + NOD_RATE * dt).fract();
            motion.phase.insert(frame.actor, phase);
            out.push(MotionOut {
                actor: frame.actor,
                state: phase.to_le_bytes().to_vec(),
                displacement: Vec3 {
                    x: 0.0,
                    y: 0.0,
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
        let mut guard = MOTION.lock().unwrap();
        let Some(motion) = guard.as_mut() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for post in posts {
            let Some(mut pose) = post.vanilla_pose else {
                continue;
            };
            let head = motion
                .skeleton_of
                .get(&post.actor)
                .and_then(|s| motion.heads.get(s))
                .copied()
                .flatten();
            let Some(head) = head.filter(|&h| (h as usize) < pose.len()) else {
                continue;
            };
            let phase = motion.phase.get(&post.actor).copied().unwrap_or(0.0);
            let angle = NOD * (phase * std::f32::consts::TAU).sin();
            let bone = &mut pose[head as usize];
            bone.rot = mul(bone.rot, about_y(angle));
            if !motion.said_pose {
                motion.said_pose = true;
                info(&format!(
                    "motion-creatures: posing the head of {:08X} ({} bones)",
                    post.actor,
                    pose.len()
                ));
            }
            out.push(PoseOut::masked(post.actor, pose, [head]));
        }
        out
    }
}

export_codemod_v04!(MotionCreatures);
