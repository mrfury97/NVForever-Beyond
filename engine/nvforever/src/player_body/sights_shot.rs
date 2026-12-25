//! A shot down the sights whose attack has no down-the-sights clip (#9701).
//!
//! `_1stperson` has a down-the-sights form of every gun's attack but one: `2hrattack4.kf`,
//! the Laser Rifle's, has no `2hrattack4is.kf` [observed: the file list of `Fallout -
//! Meshes.bsa`]. Unmodded that never shows: the rifle is aimed at the hip (camera.md §4.1).
//! With a sighting node given to it by a mod it is aimed with `2hraimis.kf`,
//! and the hip attack over that took the gun and both arms to the hip pose, 12.8 units off
//! the hold at its first frame, until it ended [observed: the clips' keys posed on
//! `_1stperson\skeleton.nif`].
//!
//! [design] Such an attack is played over the sights' hold instead: the arms stay in the
//! hold, and the gun with both arms is moved as one by what the attack does to the gun from
//! its own first frame on ([`over_the_hold`]), on `Bip01 Rotate`, which the arms and the gun
//! hang from and the camera node does not. In `2hrattack4.kf` the hands keep to the gun
//! within 0.05 units, so nothing of the shot is lost [observed: as above]; an attack whose
//! hands leave the gun would lose that. Each bone's own change added to the hold was no
//! good: the two holds' arms bend differently, so the left hand left the gun by 4 to 8
//! units and the gun turned up to 12° where the clip turns it 1.5°. The camera node, the
//! weapon's own parts (`##Bolt`), the text keys and everything else are the clip's.
//! What the original plays there is not known [observer check 9701-attack4-down-the-sights].

use bevy::math::{Affine3A, Quat, Vec3};
use fnv_nif::anim::{Channel, Key, KeyKind, Keys, TransformTrack};
use nvf_assets::actor::PreparedSkeleton;
use nvf_assets::anim_play::Clip;
use std::sync::Arc;

/// The node the arms and the gun are moved by.
const ARMS_NODE: &str = "Bip01 Rotate";
/// Keys a second of the motion.
const RATE: f32 = 60.0;

/// Whether a clip's file is a down-the-sights form (`2hrattack3is.kf`, `2hraimis.kf`).
pub(super) fn is_sights_form(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    name.strip_suffix(".kf").is_some_and(|n| n.ends_with("is"))
}

/// `attack` (a hip attack) played over `hold` (the level down-the-sights aim): the module
/// notes. `None` when the skeleton's gun does not hang from [`ARMS_NODE`].
pub(super) fn over_the_hold(attack: &Clip, hold: &Clip, skel: &PreparedSkeleton) -> Option<Clip> {
    let index = |name: &str| skel.by_name.get(name).copied().or_else(|| skel.names.iter().position(|n| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))));
    let (arms, gun) = (index(ARMS_NODE)?, index("Weapon")?);
    // The gun up to the arms' node, and the arms' node's parent, whose frame the motion is in.
    let mut chain = vec![gun];
    while *chain.last()? != arms {
        if chain.len() > skel.parents.len() {
            return None;
        }
        chain.push(skel.parents.get(*chain.last()?).copied().flatten()?);
    }
    let above = skel.parents.get(arms).copied().flatten();
    let track_of = |clip: &Clip, i: usize| clip.tracks.iter().find(|(n, _)| index(n) == Some(i)).map(|(_, t)| t.clone());
    let held: Vec<_> = chain.iter().map(|&i| (track_of(attack, i), local(skel, i, track_of(hold, i).as_deref(), hold.start))).collect();
    let gun_at = |t: f32| {
        held.iter().fold(Affine3A::IDENTITY, |m, (track, rest)| match track {
            Some(track) => posed(track, t, *rest) * m,
            None => *rest * m,
        })
    };
    let hold_gun = held.iter().fold(Affine3A::IDENTITY, |m, (_, rest)| *rest * m);
    let hold_arms = held.last()?.1;
    let (_, hold_turn, hold_place) = hold_gun.to_scale_rotation_translation();
    let (_, first_turn, first_place) = gun_at(attack.start).to_scale_rotation_translation();
    let steps = ((attack.length() * RATE).ceil() as usize).max(1);
    let (mut places, mut turns): (Vec<Key<3>>, Vec<Key<4>>) = (Vec::new(), Vec::new());
    for k in 0..=steps {
        let time = attack.start + attack.length() * k as f32 / steps as f32;
        let (_, turn, place) = gun_at(time).to_scale_rotation_translation();
        // The held gun, moved and turned as the attack has moved and turned its own.
        let gun = Affine3A::from_rotation_translation((turn * first_turn.inverse() * hold_turn).normalize(), hold_place + (place - first_place));
        let unmoved = Affine3A::from_rotation_translation(hold_turn, hold_place);
        let (_, mut turn, place) = (gun * unmoved.inverse() * hold_arms).to_scale_rotation_translation();
        if turns.last().is_some_and(|k| Quat::from_xyzw(k.value[1], k.value[2], k.value[3], k.value[0]).dot(turn) < 0.0) {
            turn = -turn;
        }
        if !(turn.is_finite() && place.is_finite()) {
            return None;
        }
        places.push(key(time, place.to_array()));
        turns.push(key(time, [turn.w, turn.x, turn.y, turn.z]));
    }
    // Kept: the tracks that move neither the arms and the gun nor the nodes above them that
    // the hold gives (`Bip01 Translate`): the camera's and the weapon's own parts'.
    let moved = |name: &str| {
        index(name).is_some_and(|i| {
            let mut up = Some(i);
            let mut below = false;
            for _ in 0..=skel.parents.len() {
                below |= up == Some(arms);
                up = up.and_then(|u| skel.parents.get(u).copied().flatten());
            }
            below || Some(i) == above
        })
    };
    let priority = attack.tracks.iter().zip(&attack.priorities).filter(|((n, _), _)| index(n).is_some_and(|i| chain.contains(&i))).map(|(_, p)| *p).max()?;
    let mut out = attack.clone();
    let (tracks, priorities) = attack.tracks.iter().cloned().zip(attack.priorities.iter().copied()).filter(|((n, _), _)| !moved(n)).unzip();
    (out.tracks, out.priorities) = (tracks, priorities);
    out.tracks.push((
        skel.names[arms].clone()?,
        Arc::new(TransformTrack {
            translation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: places }),
            rotation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: turns }),
            euler: None,
            scale: Channel::Static(None),
            per_cycle: None,
        }),
    ));
    out.priorities.push(priority);
    Some(out)
}

fn key<const N: usize>(time: f32, value: [f32; N]) -> Key<N> {
    Key { time, value, forward: [0.0; N], backward: [0.0; N], tbc: [0.0; 3] }
}

/// Node `i`'s local pose under `track` at `t`, its bind pose where the track has none.
fn local(skel: &PreparedSkeleton, i: usize, track: Option<&TransformTrack>, t: f32) -> Affine3A {
    let l = skel.locals.get(i).copied().unwrap_or_default();
    let bind = Affine3A::from_rotation_translation(l.rotation, l.translation);
    track.map_or(bind, |track| posed(track, t, bind))
}

/// The pose `track` gives at `t`, `rest`'s where it has none.
fn posed(track: &TransformTrack, t: f32, rest: Affine3A) -> Affine3A {
    let (_, turn, place) = rest.to_scale_rotation_translation();
    let turn = track.rotation_at(t).map_or(turn, |[w, x, y, z]| Quat::from_xyzw(x, y, z, w).normalize());
    Affine3A::from_rotation_translation(turn, track.translation.sample(t).map_or(place, Vec3::from_array))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::{Entity, Transform};
    use nvf_assets::anim_blend::{Animator, Mode};

    const NAMES: [&str; 8] = ["Scene Root", "Camera1st", "Bip01 Translate", ARMS_NODE, "Bip01 R UpperArm", "Bip01 R Hand", "Weapon", "Bip01 L Hand"];
    const PARENTS: [Option<usize>; 8] = [None, Some(0), Some(0), Some(2), Some(3), Some(4), Some(5), Some(3)];
    const CAMERA: usize = 1;
    const GUN: usize = 6;
    const LEFT: usize = 7;

    /// The arms rig cut down to one arm, the gun in its hand and the other hand (made up).
    fn skeleton() -> Arc<PreparedSkeleton> {
        Arc::new(PreparedSkeleton {
            names: NAMES.iter().map(|n| Some(n.to_string())).collect(),
            parents: PARENTS.to_vec(),
            locals: vec![Transform::IDENTITY; NAMES.len()],
            bind_world: vec![Affine3A::IDENTITY; NAMES.len()],
            by_name: NAMES.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..Default::default()
        })
    }

    fn track(poses: &[(f32, Vec3, Quat)]) -> Arc<TransformTrack> {
        Arc::new(TransformTrack {
            translation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: poses.iter().map(|(t, p, _)| key(*t, p.to_array())).collect() }),
            rotation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: poses.iter().map(|(t, _, q)| key(*t, [q.w, q.x, q.y, q.z])).collect() }),
            euler: None,
            scale: Channel::Static(None),
            per_cycle: None,
        })
    }

    fn clip(tracks: Vec<(&str, i32, Arc<TransformTrack>)>, stop: f32) -> Clip {
        Clip {
            name: "Attack4".into(), start: 0.0, stop, frequency: 1.0, cycle_type: 2, priorities: tracks.iter().map(|t| t.1).collect(),
            tracks: tracks.into_iter().map(|(n, _, t)| (n.to_string(), t)).collect(), skipped: 0, accum_root: None, text_keys: vec![(0.2, "Hit".into())],
            visibility: vec![], emitters: vec![], materials: vec![], free: vec![], free_visibility: vec![], lights: vec![],
        }
    }

    /// The hold: the gun up at the eye. The left hand's place is set to hold the gun.
    fn hold() -> Clip {
        let still = |p: Vec3, q: Quat| track(&[(0.0, p, q)]);
        clip(vec![
            ("Bip01 Translate", 10, still(Vec3::ZERO, Quat::IDENTITY)),
            (ARMS_NODE, 10, still(Vec3::ZERO, Quat::IDENTITY)),
            ("Bip01 R UpperArm", 30, still(Vec3::new(8.0, 0.0, 110.0), Quat::from_rotation_x(0.6))),
            ("Bip01 R Hand", 30, still(Vec3::new(0.0, 20.0, 0.0), Quat::from_rotation_x(-0.6))),
            ("Weapon", 30, still(Vec3::new(-1.0, 3.0, 2.0), Quat::IDENTITY)),
            ("Bip01 L Hand", 30, still(Vec3::new(4.0, 38.0, 112.0), Quat::IDENTITY)),
        ], 1.0)
    }

    /// The hip attack: the arm bent another way, the gun lower and to the side, kicked
    /// back 9 units at 0.3 s. Its numbers are made up, as the hold's are.
    fn hip_attack() -> Clip {
        let arm = |t: f32, back: f32, up: f32| (t, Vec3::new(20.0, -7.0 - back, 96.0), Quat::from_rotation_x(0.2 + up));
        let still = |p: Vec3, q: Quat| track(&[(0.0, p, q)]);
        clip(vec![
            ("Camera1st", 40, track(&[(0.0, Vec3::ZERO, Quat::IDENTITY), (0.3, Vec3::new(0.0, -3.0, 0.0), Quat::IDENTITY), (0.8, Vec3::ZERO, Quat::IDENTITY)])),
            ("Bip01 Translate", 10, still(Vec3::ZERO, Quat::IDENTITY)),
            (ARMS_NODE, 40, still(Vec3::ZERO, Quat::IDENTITY)),
            ("Bip01 R UpperArm", 40, track(&[arm(0.0, 0.0, 0.0), arm(0.3, 9.0, 0.02), arm(0.8, 0.0, 0.0)])),
            ("Bip01 R Hand", 40, still(Vec3::new(0.0, 20.0, 0.0), Quat::from_rotation_x(-0.2))),
            ("Weapon", 40, still(Vec3::new(-1.0, 3.0, 2.0), Quat::IDENTITY)),
            ("##Bolt", 40, still(Vec3::X, Quat::IDENTITY)),
        ], 0.8)
    }

    /// The gun, the left hand in the gun's frame and the camera node with the hold playing
    /// and `attack` over it from its start, `t` seconds in.
    fn shot(attack: Option<&Arc<Clip>>, t: f32) -> (Affine3A, Vec3, Vec3) {
        let mut a = Animator::new(skeleton(), vec![Entity::PLACEHOLDER; NAMES.len()], None);
        a.begin();
        a.want(&Arc::new(hold()), 1, 1.0, Mode::Loop, 0.0);
        if let Some(c) = attack {
            a.want(c, 2, 1.0, Mode::Once, 0.0);
        }
        a.end();
        a.advance(t, 1.0);
        a.pose();
        let gun = a.model_space(GUN);
        (gun, gun.inverse().transform_point3(a.model_space(LEFT).translation.into()), a.model_space(CAMERA).translation.into())
    }

    #[test]
    fn a_shot_without_a_sights_clip_kicks_the_gun_from_the_sights_and_brings_it_back() {
        let (attack, held) = (Arc::new(hip_attack()), shot(None, 0.0));
        let at = |c: &Arc<Clip>, t: f32| (Vec3::from(shot(Some(c), t).0.translation) - Vec3::from(held.0.translation), shot(Some(c), t));
        // The bug: the hip clip takes the gun off the sights from its first frame.
        assert!(at(&attack, 0.0).0.length() > 8.0, "{}", at(&attack, 0.0).0);
        let over = Arc::new(over_the_hold(&attack, &hold(), &skeleton()).unwrap());
        for t in [0.0, 0.8] {
            assert!(at(&over, t).0.length() < 1e-3, "at {t} s the gun is on the hold: {}", at(&over, t).0);
        }
        for t in [0.05, 0.3, 0.5, 0.7] {
            let (moved, (gun, left, camera)) = at(&over, t);
            // The gun moves and turns as the hip clip moves and turns it from its start.
            let (hip, hip_first) = (at(&attack, t).1 .0, at(&attack, 0.0).1 .0);
            let kick = Vec3::from(hip.translation - hip_first.translation);
            assert!((moved - kick).length() < 0.05, "at {t} s: moved {moved}, the clip's kick {kick}");
            let turn = |a: Affine3A, b: Affine3A| (a.to_scale_rotation_translation().1 * b.to_scale_rotation_translation().1.inverse()).normalize();
            assert!(turn(gun, held.0).angle_between(turn(hip, hip_first)) < 2e-3);
            // The left hand stays where it holds the gun, and the camera node goes as the clip has it.
            assert!((left - held.1).length() < 1e-3, "at {t} s the left hand is {} off the gun", (left - held.1).length());
            assert!((camera - at(&attack, t).1 .2).length() < 1e-4);
        }
        assert!((at(&over, 0.3).0.y + 9.0).abs() < 0.5, "it does kick: {}", at(&over, 0.3).0);
        // The shot's keys and the weapon's own parts are the clip's.
        assert_eq!(over.text_keys, attack.text_keys);
        assert!(over.tracks.iter().any(|(n, _)| n == "##Bolt"));
        assert_eq!(over.tracks.len(), over.priorities.len());
    }

    #[test]
    fn only_a_file_ending_in_is_is_a_sights_form() {
        for (path, is) in [(r"meshes\characters\_1stperson\2hrattack3is.kf", true), (r"meshes\characters\_1stperson\2hrattack4.kf", false), (r"m\2HRAimIS.kf", true), ("2hraim.kf", false)] {
            assert_eq!(is_sights_form(path), is, "{path}");
        }
    }
}
