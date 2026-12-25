//! True iron sights: while the player aims down a gun's sights in first person, the arms
//! and the weapon move so the gun's sight line runs through the eye.
//!
//! - **The point** [observed: varmintrifle.nif, 10mmpistol.nif, huntingshotgun.nif,
//!   cowboyrepeater.nif, 357revolver.nif in `Fallout - Meshes.bsa`]: each weapon model
//!   has a node `##SightingNode` under its root, behind the gun (−3.8 to −25.8 units along
//!   the barrel's axis, the model's +X) at the height of the sights (7.25–8.14 units, the
//!   barrel's `ProjectileNode` lower at 4.05–7.0), turned as `ProjectileNode` is.
//!   [hypothesis] It marks where the eye goes when the sights are used.
//! - **The look** [observed: the owner's screenshots, 2026-10-20, Varmint Rifle and
//!   Weathered 10mm Pistol at 1280×720, hip, aimed as the game ships, aimed with true iron
//!   sights]: aimed as shipped, the rear sight sits about 60–85 px below the middle of the
//!   frame; with true iron sights the front post is at the middle and the gun is higher
//!   and nearer the eye. The world's framing is the same in both: only the weapon moves.
//! - **What is moved** [design]: `Bip01 Translate`, the node above the arms that the
//!   sway also moves (`view_sway.rs`), so both hands stay on the gun; the camera node
//!   beside it stays put. It is turned about the sighting point so the barrel's axis lies
//!   along the view, then moved so the point lands on the eye. The sway is laid over it.
//! - **Timing** [design: the owner, 2026-10-24, "quite snappy"; not captured]: the gun
//!   has its own share of the way, apart from the zoom's (`nvf_play::aim_zoom`, 0.25 s):
//!   it comes up over [`SIGHTS_IN_SECONDS`] and goes down over [`SIGHTS_OUT_SECONDS`]
//!   while Block is held or let go (`AimZoom::aimed`), and the share is eased
//!   ([`ease`]) so the gun starts and settles gently instead of at full speed.
//! - **Which weapons** [design: the owner, 2026-10-20, "laser rifle should not have a
//!   true iron sight check its nif for the sight node"]: a gun with a Sight FOV whose
//!   model has a sighting node. The laser rifle, laser pistol and minigun models have
//!   none and keep the original aim; the plasma rifle has one [observed:
//!   laserrifle.nif, laserpistol.nif, minigun.nif, plasmarifle.nif]. Whether the first
//!   person plays the down-the-sights clip is the weapon's "Don't Use 1st Person IS
//!   Animations" flag, not the node: the lasers and the minigun have it and keep the hip
//!   pose, the view only zooming; the Plasma Pistol has neither flag nor node and raises
//!   its gun unaligned (`player_body.rs`, `plays_sights_clips`; camera.md §4.1, #8381).
//! - The node is named `##SightingNode` on most guns and `SightingNode` (once
//!   `SightingNOde`) on 18 others: cowboy repeaters, the .32 snubnose, the .44 magnums,
//!   the heavy-frame 10mms [observed: docs/spec-notes/nif-node-audit.md row 1].
//! - **Eye relief** [design: the owner, 2026-11-17, video of the Trail Carbine down its
//!   sights: the right forearm filled the bottom of the view]: the lever-action rifles'
//!   node lies on the receiver, about 12 units behind the trigger (Trail Carbine −8.1,
//!   Cowboy Repeater −6.1 along +X; the Varmint Rifle's −12.6) [observed:
//!   trailcarbine.nif, cowboyrepeater.nif, varmintrifle.nif, `fnvtool nif decode`], so
//!   with the node on the eye the gripping hand came to the eye's own depth (0.35 and −1.6
//!   units ahead; the Varmint Rifle's 14.8) and the forearm reached back past the camera.
//!   The gun is then pushed on along the line of sight until the right hand is
//!   [`MIN_GRIP_AHEAD`] ahead of the eye ([`eye_relief`]): the sights stay lined up on the
//!   eye, a little further out. That was 12 units at first, with the arms drawn at their
//!   own field of view while the view zoomed; the rear sight ring then sat about 16 units
//!   out, small in the middle of the view.
//! - **The gun zooms with the view** [design: the owner, 2026-11-30, a screenshot of the
//!   original's Cowboy Repeater down its sights: the rear sight ring fills about two fifths
//!   of the view's height with the front post in it, the receiver below, no hand; camera.md
//!   §4 "both points of view zoom" (hypothesis)]: while the sights come up the arms rig is
//!   drawn as at the unzoomed view, the share of the way the sights are up
//!   (`player_body.rs`, the lens), so it is magnified as the world is. The hand and
//!   forearm, below and beside the line of sight, leave the frame, so the hand only needs
//!   to be 3 units ahead of the eye: the Cowboy Repeater's ring then fills about a third of
//!   the view's height (smoke `sights-cowboy-repeater`). Not with a 3D scope (its own eye
//!   point and lens).
//! - **During a shot** [design: #4960; the owner, 2026-11-29, the plain way, "close to
//!   original"]: while an attack's, a reload's or a jam's clip is in, the sights line up
//!   the gun as it was last only held ([`to_line_up`]), not the gun the clip moves. The
//!   clip's kick, a lever worked and the clip's move of the camera node then play over the
//!   lined-up hold as the clip has them, as in the original, which has no true iron
//!   sights. Lined up on the moving gun, the sights undid each shot's motion by turning the
//!   whole arms rig the other way about the eye. The CG02 BB gun's `2hrattackrightis.kf`
//!   turns the gun muzzle up, about 80° off its hold, to work the lever, so the rig turned
//!   as far and the right forearm and sleeve swung across the view [observed: smoke
//!   `sights-fire-bbgun`; animation.md §9.5]. The original is broken there in its own
//!   way: the hand, the sleeve and the barrel pass through the camera during the stroke
//!   [observed: the owner's recording, animation.md §9.5]. So this is not parity.
//! - **The kick stays off the eye** [design: the owner, 2026-11-30, the Service Rifle
//!   fired down its sights: the rear sight came through the camera on each shot (smoke
//!   `sights-fire-service-rifle`)]: the shot's clip, played over the lined-up hold, and the
//!   sway's recoil pull the gun straight back, past the eye. While such a clip is in, the
//!   gun is kept out along the view so the sights come no nearer the eye than where they
//!   are held, less [`KICK_BACK`]; the clip's turn of the gun and its moves up and aside
//!   still play.
//! - **A pose already down the sights** [design: #6373; hypothesis, not checked with the
//!   packs]: kNVSE animation packs (`Rock_SingleShotgun`, `Rock_CaravanShotgun`) replace
//!   `2hraimis.kf` with a pose made for the original, which has no true iron sights, so
//!   [hypothesis] the pack itself holds the sights on the eye's line with the eye some
//!   way behind them (on the stock). Lined up as the stock clips are, the gun came back
//!   until the right hand was [`MIN_GRIP_AHEAD`] ahead of the eye, and with such a pose's
//!   forearm running back level under the line of sight, the sleeve and hand filled the
//!   lower middle of the view with only the sights or the barrel's tip above them
//!   [observed: player reports R-H5PF2BBV and R-M8GWGC6R, screenshots]. While a kNVSE
//!   replacement of the down-the-sights clip is in (`player_body.rs`,
//!   `Rig::replaced_aim_in`) and its pose already lies on the eye's line
//!   ([`authored_share`]), the gun keeps the clip's own distance from the eye when that is
//!   more than the eye relief ([`kept_relief`]). The stock clips are lined up as before.
//! - While the sights are on the eye (any share of the way) the crosshair is not drawn
//!   (`nvf_play::aim_zoom::TrueSights`) [design: the owner, 2026-10-20].
//! - A switch of the settings page's Gameplay tab, on by default
//!   (`--no-true-iron-sights`); off, aiming is the original's and the crosshair stays.

use bevy::math::{Affine3A, Quat, Vec3};

/// The weapon model's node that marks the eye's place down the sights.
/// (matched without regard to case).
pub const SIGHTING_NODES: [&str; 2] = ["##SightingNode", "SightingNode"];

/// [design] Choose the existing pose solver's anchor. A custom scope can
/// request alignment independently of the optional iron-sights setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alignment {
    None,
    Node,
    Lens,
}

pub(crate) fn alignment(
    true_sights: bool,
    has_node: bool,
    has_lens: bool,
    native_lens: bool,
    custom_scope: bool,
) -> Alignment {
    if (native_lens || custom_scope) && has_lens {
        Alignment::Lens
    } else if has_node && (true_sights || custom_scope) {
        Alignment::Node
    } else {
        Alignment::None
    }
}

/// Seconds for the gun to come up onto the eye [design: a little slower than the zoom].
pub const SIGHTS_IN_SECONDS: f32 = 0.35;
/// Seconds for the gun to go back down when Block is let go [design].
pub const SIGHTS_OUT_SECONDS: f32 = 0.3;

/// The least the gripping hand lies ahead of the eye down the sights, units (the Varmint
/// Rifle's own is 14.8) [design: 12 at first (2026-11-17); 3 since the arms zoom with the
/// view (the owner, 2026-11-30: the Cowboy Repeater's sights sat too far from the eye)].
pub const MIN_GRIP_AHEAD: f32 = 3.0;

/// The most a clip's kick (an attack's, with the sway's recoil) may bring the sights nearer
/// the eye than they are held, units; past it the gun is kept out along the view
/// (`player_body.rs` `keep_sights_ahead`) [design: the owner, 2026-11-30, the Service
/// Rifle's rear sight came through the camera on each shot down the sights].
pub const KICK_BACK: f32 = 0.5;

/// How far past the eye along the line of sight the sighting point `sight` goes, so the
/// hand at `grip` lies at least [`MIN_GRIP_AHEAD`] ahead of the eye; the weapon looks
/// along `barrel`. 0 when the hand is already that far ahead of the point.
pub fn eye_relief(sight: Vec3, barrel: Vec3, grip: Vec3) -> f32 {
    let Some(barrel) = barrel.try_normalize() else { return 0.0 };
    (MIN_GRIP_AHEAD - (grip - sight).dot(barrel)).max(0.0)
}

/// How far off the eye's line, in degrees between the barrel and the view, a clip's own
/// pose may hold the gun and still count in full as already down the sights, and from
/// how far it no longer counts ([`authored_share`]) [design: #6373; the stock
/// `2hraimis.kf` holds the rear sight 60–85 px below the middle of a 720-line frame,
/// several degrees off].
pub const AUTHORED_DEGREES: (f32, f32) = (1.5, 3.0);
/// The same for the sighting point's distance from the eye's line, units [design].
pub const AUTHORED_OFFSET: (f32, f32) = (0.6, 1.2);

/// How much (0–1) the clip's own pose already holds the gun down its sights: the barrel
/// along the view and the sighting point on the eye's line, ahead of the eye. 1 within
/// the first of [`AUTHORED_DEGREES`] and [`AUTHORED_OFFSET`], 0 past the second of
/// either, eased between, so a clip fading in moves the gun smoothly.
pub fn authored_share(eye: Vec3, view: Vec3, sight: Vec3, barrel: Vec3) -> f32 {
    let (Some(view), Some(barrel)) = (view.try_normalize(), barrel.try_normalize()) else { return 0.0 };
    let to = sight - eye;
    let depth = to.dot(view);
    if depth <= 0.0 {
        return 0.0;
    }
    let off = (to - view * depth).length();
    let angle = barrel.angle_between(view).to_degrees();
    let within = |x: f32, (full, none): (f32, f32)| 1.0 - ease((x - full) / (none - full));
    within(angle, AUTHORED_DEGREES).min(within(off, AUTHORED_OFFSET))
}

/// How far past the eye along the line of sight the sighting point goes: the eye relief
/// ([`eye_relief`]), or, as far as the clip's own pose is already down the sights
/// ([`authored_share`]), the clip's own distance of the point ahead of the eye when that
/// is more. The gun is then never pulled back towards the eye past where a pose made for
/// aiming holds it (#6373).
pub fn kept_relief(eye: Vec3, view: Vec3, sight: Vec3, barrel: Vec3, grip: Option<Vec3>) -> f32 {
    let relief = grip.map_or(0.0, |g| eye_relief(sight, barrel, g));
    let Some(v) = view.try_normalize() else { return relief };
    let own = (sight - eye).dot(v);
    relief + (own - relief).max(0.0) * authored_share(eye, view, sight, barrel)
}

/// The share of the way (0–1, not eased) after `dt` seconds, going up while `aimed`.
/// (With movement inertia the gun moves along the settling curve over the aim's times
/// instead: `nvf_play::ease::Settled`, `nvf_play::inertia::AIM_IN_SECONDS`.)
pub fn step(share: f32, aimed: bool, dt: f32) -> f32 {
    step_over(share, aimed, dt, SIGHTS_IN_SECONDS, SIGHTS_OUT_SECONDS)
}

/// [`step`] over `rise` seconds up and `fall` down (Weapon Handling's pace, nvf_play
/// `inertia::MovementInertia::aim_seconds`).
pub fn step_over(share: f32, aimed: bool, dt: f32, rise: f32, fall: f32) -> f32 {
    let dt = dt.clamp(0.0, 0.25);
    if aimed {
        (share + dt / rise.max(1e-3)).min(1.0)
    } else {
        (share - dt / fall.max(1e-3)).max(0.0)
    }
}

/// The share eased at both ends (smootherstep: no speed and no jolt at 0 and at 1).
pub fn ease(share: f32) -> f32 {
    let t = share.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// The change (in the rig's model space) that takes the sighting point `sight`, whose
/// weapon looks along `barrel`, to the eye `eye` looking along `view`, a share `s` (0–1)
/// of the way: turned about the point, then moved.
pub fn correction(eye: Vec3, view: Vec3, sight: Vec3, barrel: Vec3, s: f32) -> Affine3A {
    let s = s.clamp(0.0, 1.0);
    let (Some(view), Some(barrel)) = (view.try_normalize(), barrel.try_normalize()) else { return Affine3A::IDENTITY };
    let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(barrel, view), s);
    let to = sight + (eye - sight) * s;
    Affine3A::from_translation(to) * Affine3A::from_quat(turn) * Affine3A::from_translation(-sight)
}

/// A gun for the sights to line up, all in one frame: the camera node, the sighting point
/// and the barrel's axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    pub eye: Vec3,
    pub sight: Vec3,
    pub barrel: Vec3,
}

/// The gun the sights line up this frame. While the gun is only held: the gun as it is
/// (`now`), kept in `held`. While an attack's, a reload's or a jam's clip moves it
/// (`clip_moves`): the gun kept from before the clip, so the clip's motion of the gun, the
/// arms and the camera node plays over a lined-up hold as the clip has it; the gun as it is
/// when none was kept (a shot while the sights come up from the hip).
pub fn to_line_up(held: &mut Option<Aim>, now: Aim, clip_moves: bool) -> Aim {
    match (clip_moves, *held) {
        (true, Some(h)) => h,
        (true, None) => now,
        (false, _) => {
            *held = Some(now);
            now
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_scope_prefers_measured_glass_then_a_live_node() {
        use Alignment::{Lens, Node, None};
        assert_eq!(alignment(false, true, false, false, true), Node);
        assert_eq!(alignment(false, true, true, false, true), Lens);
        assert_eq!(alignment(false, false, true, false, true), Lens);
        assert_eq!(alignment(true, false, false, false, true), None);
        assert_eq!(alignment(false, true, true, true, true), Lens);
        assert_eq!(alignment(false, true, true, false, false), None);
        assert_eq!(alignment(true, true, true, false, false), Node);
    }

    #[test]
    fn the_full_correction_puts_the_sights_on_the_eye_along_the_view() {
        let eye = Vec3::new(0.0, 0.0, 118.0);
        let view = Vec3::new(0.0, 1.0, 0.2);
        let sight = Vec3::new(6.0, 10.0, 105.0);
        let barrel = Vec3::new(0.1, 1.0, -0.05);
        let m = correction(eye, view, sight, barrel, 1.0);
        assert!((m.transform_point3(sight) - eye).length() < 1e-4);
        let along = m.transform_vector3(barrel).normalize();
        assert!(along.dot(view.normalize()) > 0.99999);
        // A point down the barrel lies on the line of sight.
        let front = m.transform_point3(sight + barrel.normalize() * 40.0);
        assert!((front - eye).normalize().dot(view.normalize()) > 0.99999);
    }

    #[test]
    fn a_grip_near_the_sighting_point_pushes_the_gun_out_along_the_sight_line() {
        let eye = Vec3::new(0.0, 0.0, 118.0);
        let view = Vec3::new(0.0, 1.0, 0.1).normalize();
        let barrel = Vec3::new(0.05, 1.0, 0.0);
        let sight = Vec3::new(4.0, 10.0, 110.0);
        // A lever-action rifle: the hand only 0.4 ahead of the sighting point.
        let side = Vec3::new(3.5, 0.0, -5.6);
        let side = side - barrel.normalize() * side.dot(barrel.normalize());
        let grip = sight + barrel.normalize() * 0.4 + side;
        let relief = eye_relief(sight, barrel, grip);
        assert!((relief - (MIN_GRIP_AHEAD - 0.4)).abs() < 1e-3, "{relief}");
        let m = correction(eye + view * relief, view, sight, barrel, 1.0);
        // The hand is MIN_GRIP_AHEAD ahead of the eye and the sights still lie on the eye's line.
        assert!(((m.transform_point3(grip) - eye).dot(view) - MIN_GRIP_AHEAD).abs() < 1e-3);
        let (rear, front) = (m.transform_point3(sight), m.transform_point3(sight + barrel.normalize() * 40.0));
        assert!((rear - eye).normalize().dot(view) > 0.99999 && (front - eye).normalize().dot(view) > 0.99999);
        // A rifle whose hand is well ahead is left where it was.
        assert_eq!(eye_relief(sight, barrel, sight + barrel.normalize() * 27.0), 0.0);
    }

    /// A shotgun's right hand under the sights, 9 units behind the sighting point, and its
    /// forearm running back level below the line of sight (synthetic; the shape of a pack
    /// pose made for aiming, #6373).
    fn shouldered(eye: Vec3, view: Vec3, ahead: f32, drop: f32, tilt: f32) -> (Vec3, Vec3, Vec3) {
        let view = view.normalize();
        let down = Vec3::new(0.0, 0.0, -1.0);
        let barrel = (Quat::from_rotation_x(tilt.to_radians()) * view).normalize();
        let sight = eye + view * ahead + down * drop;
        let grip = sight - barrel * 9.0 + down * 2.5;
        (sight, barrel, grip)
    }

    #[test]
    fn a_pose_already_down_the_sights_keeps_its_own_distance_from_the_eye() {
        let (eye, view) = (Vec3::new(0.0, -3.7, 118.0), Vec3::Y);
        let (sight, barrel, grip) = shouldered(eye, view, 14.0, 0.0, 0.0);
        assert_eq!(authored_share(eye, view, sight, barrel), 1.0);
        // The stock relief alone would bring the hand to 3 units ahead of the eye: the
        // sight to 12 units out, 2 nearer than the pack holds it.
        assert!((eye_relief(sight, barrel, grip) - (MIN_GRIP_AHEAD + 9.0)).abs() < 1e-3);
        let kept = kept_relief(eye, view, sight, barrel, Some(grip));
        assert!((kept - 14.0).abs() < 1e-3, "{kept}");
        // Lined up with it, the pose is left as the clip has it.
        let m = correction(eye + view * kept, view, sight, barrel, 1.0);
        for p in [sight, grip, grip - barrel * 20.0] {
            assert!((m.transform_point3(p) - p).length() < 1e-3, "{p}");
        }
    }

    #[test]
    fn a_pose_already_down_the_sights_with_the_eye_on_the_stock_keeps_the_hand_out_of_the_eye() {
        // The pack holds the sight 5 units out, so the hand is 4 units behind the eye:
        // the eye relief (the hand 3 units ahead, the sight 12 out) is the larger and wins.
        let (eye, view) = (Vec3::new(0.0, -3.7, 118.0), Vec3::Y);
        let (sight, barrel, grip) = shouldered(eye, view, 5.0, 0.0, 0.0);
        let kept = kept_relief(eye, view, sight, barrel, Some(grip));
        assert!((kept - eye_relief(sight, barrel, grip)).abs() < 1e-3, "{kept}");
        assert!(kept > 5.0);
    }

    #[test]
    fn the_stock_low_hold_is_lined_up_as_before() {
        // The stock `2hraimis.kf`: the gun low, the rear sight well below the eye's line.
        let (eye, view) = (Vec3::new(0.0, -3.7, 118.0), Vec3::Y);
        let (sight, barrel, grip) = shouldered(eye, view, 18.0, 4.0, 2.0);
        assert_eq!(authored_share(eye, view, sight, barrel), 0.0);
        assert_eq!(kept_relief(eye, view, sight, barrel, Some(grip)), eye_relief(sight, barrel, grip));
        // Off by the angle alone, or by the offset alone, is enough.
        let (s, b, _) = shouldered(eye, view, 18.0, 0.0, AUTHORED_DEGREES.1 + 0.5);
        assert_eq!(authored_share(eye, view, s, b), 0.0);
        let (s, b, _) = shouldered(eye, view, 18.0, AUTHORED_OFFSET.1 + 0.2, 0.0);
        assert_eq!(authored_share(eye, view, s, b), 0.0);
        // A sighting point behind the eye is no pose down the sights.
        let (s, b, _) = shouldered(eye, view, -2.0, 0.0, 0.0);
        assert_eq!(authored_share(eye, view, s, b), 0.0);
    }

    #[test]
    fn the_kept_distance_comes_in_smoothly_as_the_pose_nears_the_line() {
        let (eye, view) = (Vec3::new(0.0, -3.7, 118.0), Vec3::Y);
        let mut last = None;
        // A clip fading in: the sight rising from 1.2 units below the line onto it.
        for i in 0..=48 {
            let drop = AUTHORED_OFFSET.1 * (1.0 - i as f32 / 48.0);
            let (sight, barrel, grip) = shouldered(eye, view, 14.0, drop, 0.0);
            let kept = kept_relief(eye, view, sight, barrel, Some(grip));
            if let Some(l) = last {
                assert!(kept >= l - 1e-4 && kept - l < 0.25, "{l} -> {kept} at step {i}");
            }
            last = Some(kept);
        }
        assert!((last.unwrap() - 14.0).abs() < 1e-3);
        // Without a hand to measure, the clip's own distance still holds.
        let (sight, barrel, _) = shouldered(eye, view, 14.0, 0.0, 0.0);
        assert!((kept_relief(eye, view, sight, barrel, None) - 14.0).abs() < 1e-3);
    }

    #[test]
    fn the_share_comes_up_and_goes_down_at_its_own_pace() {
        let mut s = 0.0;
        for _ in 0..10 {
            s = step(s, true, SIGHTS_IN_SECONDS / 10.0);
        }
        assert!((s - 1.0).abs() < 1e-5);
        assert_eq!(step(1.0, true, 0.1), 1.0);
        let down = step(1.0, false, SIGHTS_OUT_SECONDS / 2.0);
        assert!((down - 0.5).abs() < 1e-5);
        assert_eq!(step(0.1, false, 1.0), 0.0);
    }

    #[test]
    fn the_ease_is_gentle_at_both_ends() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-6);
        assert!((ease(0.5) - 0.5).abs() < 1e-6);
        // Slow at the ends: the first and last tenths cover far less than a tenth.
        assert!(ease(0.1) < 0.02);
        assert!(1.0 - ease(0.9) < 0.02);
    }

    #[test]
    fn no_share_changes_nothing_and_half_goes_half_way() {
        let (eye, view, sight, barrel) = (Vec3::new(0.0, 0.0, 118.0), Vec3::Y, Vec3::new(4.0, 12.0, 108.0), Vec3::Y);
        let none = correction(eye, view, sight, barrel, 0.0);
        assert!((none.transform_point3(Vec3::new(3.0, 5.0, 7.0)) - Vec3::new(3.0, 5.0, 7.0)).length() < 1e-5);
        let half = correction(eye, view, sight, barrel, 0.5);
        assert!((half.transform_point3(sight) - (sight + eye) / 2.0).length() < 1e-4);
    }

    #[test]
    fn the_correction_turns_and_moves_with_the_frame_it_is_taken_in() {
        // Taken in a node's parent's frame it is the same change as taken in the model's.
        let (eye, view, sight, barrel) = (Vec3::new(0.0, -3.7, 118.0), Vec3::new(0.0, 1.0, -0.1), Vec3::new(1.0, 4.8, 114.4), Vec3::new(0.05, 1.0, 0.1));
        let frame = Affine3A::from_rotation_translation(Quat::from_euler(bevy::math::EulerRot::XYZ, 0.4, -0.2, 0.9), Vec3::new(3.0, -2.0, 118.0));
        let into = frame.inverse();
        let model = correction(eye, view, sight, barrel, 0.7);
        let local = correction(into.transform_point3(eye), into.transform_vector3(view), into.transform_point3(sight), into.transform_vector3(barrel), 0.7);
        let p = Vec3::new(9.0, -8.0, 100.0);
        assert!(((frame * local * into).transform_point3(p) - model.transform_point3(p)).length() < 1e-3);
    }

    /// The CG02 BB gun's shot down the sights (`2hrattackrightis.kf`, #4960): working the
    /// lever, the clip turns the gun muzzle up 78° off its hold.
    #[test]
    fn a_shot_that_tips_the_gun_leaves_the_arms_where_the_held_gun_lines_them_up() {
        let (eye, view) = (Vec3::new(0.0, -3.7, 118.0), Vec3::Y);
        let held = Aim { eye, sight: Vec3::new(0.1, 1.1, 114.4), barrel: Vec3::Y };
        let (hand, shoulder) = (Vec3::new(3.6, -1.0, 110.4), Vec3::new(8.9, -21.4, 102.6));
        let tip = Quat::from_rotation_x(78f32.to_radians());
        let tipped = Aim { eye, sight: hand + tip * (held.sight - hand), barrel: tip * held.barrel };
        let on = |aim: Aim| correction(aim.eye, view, aim.sight, aim.barrel, 1.0).transform_point3(shoulder);
        // Lined up on the tipped gun the arms turn the other way about the eye: the shoulder
        // comes up past it.
        assert!(on(tipped).z > eye.z, "{}", on(tipped));
        // Lined up on the held gun it stays below the eye, where the hold has it.
        assert!(on(held).z < eye.z - 10.0, "{}", on(held));
        let mut kept = None;
        assert_eq!(to_line_up(&mut kept, held, false), held);
        assert_eq!(to_line_up(&mut kept, tipped, true), held);
    }

    #[test]
    fn the_held_gun_is_kept_only_while_it_is_held() {
        let a = Aim { eye: Vec3::ZERO, sight: Vec3::Y, barrel: Vec3::Y };
        let b = Aim { sight: Vec3::X, ..a };
        let mut kept = None;
        // A clip moving the gun before any hold was kept: the gun as it is.
        assert_eq!(to_line_up(&mut kept, a, true), a);
        assert_eq!(kept, None);
        assert_eq!(to_line_up(&mut kept, a, false), a);
        assert_eq!(to_line_up(&mut kept, b, true), a);
        // Held again: the new hold.
        assert_eq!(to_line_up(&mut kept, b, false), b);
        assert_eq!(kept, Some(b));
    }
}
