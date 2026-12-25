//! The third-person body's aim at each V.A.T.S. shot, for the log (#9478): the pitch the
//! aim clips blend by, the direction to the mark, and the clips on the arms and spine with
//! their weights. A player report had the body bent over during the attacks, and nothing in
//! the log said how it was posed.
//!
//! The pitch is `Player::pitch`, which the mode turns onto the mark as each shot leaves
//! (`nvf_play::vats_mode`, `face`), not the attack camera's: that camera only reads the
//! player (docs/design/vats-mode.md §11.10).

use fnv_actor::player_clips::Stance;
use nvf_assets::anim_blend::Layer;

use super::{TAG_AIM, TAG_ATTACK};

/// One clip layer as the line shows it.
struct Shown<'a> {
    clip: &'a str,
    /// Its share now, and the share it is heading for.
    weight: f32,
    target: f32,
    /// How far it has faded in.
    ease: f32,
}

/// The pitch (radians, negative down) from `eye` to `point`.
fn pitch_to(eye: [f32; 3], point: [f32; 3]) -> f32 {
    let across = (point[0] - eye[0]).hypot(point[1] - eye[1]);
    (point[2] - eye[2]).atan2(across)
}

/// Whether the layer is the hold's (level, up or down) or the attack's.
fn shows(tag: u32) -> bool {
    (TAG_AIM..TAG_AIM + 3).contains(&tag) || (TAG_ATTACK..TAG_ATTACK + 3).contains(&tag)
}

fn line(shot: u32, pitch: f32, to_mark: Option<f32>, stance: Stance, clips: &[Shown]) -> String {
    let mark = to_mark.map_or_else(|| "no mark".to_string(), |p| format!("{:.1}° from the eye to the mark", p.to_degrees()));
    let clips: Vec<String> = clips.iter().map(|c| format!("{} {:.2} (to {:.2}, faded in {:.2})", c.clip, c.weight, c.target, c.ease)).collect();
    let clips = if clips.is_empty() { "none".to_string() } else { clips.join(", ") };
    format!("vats mode: body aim at shot {shot}: pitch {:.1}° ({mark}), stance {stance:?}; clips: {clips}", pitch.to_degrees())
}

/// Log the pose of shot `shot`, just posed with `layers`, at `pitch`.
pub(super) fn log(shot: u32, pitch: f32, eye: [f32; 3], mark: Option<[f32; 3]>, stance: Stance, layers: &[Layer]) {
    let clips: Vec<Shown> = layers.iter().filter(|l| shows(l.tag)).map(|l| Shown { clip: &l.clip.name, weight: l.weight, target: l.target, ease: l.ease }).collect();
    bevy::log::info!("{}", line(shot, pitch, mark.map(|p| pitch_to(eye, p)), stance, &clips));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_gives_the_pitch_the_mark_and_the_clip_weights() {
        // The reported shot: an ant's head 811 units away, below the eye.
        let to_mark = pitch_to([0.0, 0.0, 112.0], [0.0, 811.0, 40.0]);
        assert!((to_mark.to_degrees() + 5.07).abs() < 0.01, "{}", to_mark.to_degrees());
        let clips = [
            Shown { clip: "2hrAim", weight: 0.94, target: 0.93, ease: 1.0 },
            Shown { clip: "2hrAimDown", weight: 0.06, target: 0.07, ease: 0.5 },
        ];
        assert_eq!(
            line(2, -6f32.to_radians(), Some(to_mark), Stance::Stand, &clips),
            "vats mode: body aim at shot 2: pitch -6.0° (-5.1° from the eye to the mark), stance Stand; clips: 2hrAim 0.94 (to 0.93, faded in 1.00), 2hrAimDown 0.06 (to 0.07, faded in 0.50)"
        );
        assert_eq!(line(1, 0.0, None, Stance::Sneak, &[]), "vats mode: body aim at shot 1: pitch 0.0° (no mark), stance Sneak; clips: none");
    }

    #[test]
    fn only_the_holds_and_the_attacks_clips_are_shown() {
        for tag in [TAG_AIM, TAG_AIM + 1, TAG_AIM + 2, TAG_ATTACK, TAG_ATTACK + 2] {
            assert!(shows(tag), "{tag}");
        }
        for tag in [super::super::TAG_IDLE, super::super::TAG_GRIP, super::super::TAG_RELOAD] {
            assert!(!shows(tag), "{tag}");
        }
    }
}
