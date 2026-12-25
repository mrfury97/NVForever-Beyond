//! The view zooms in while the player aims down the sights.
//!
//! - **What zooms**: Block held (`PlayerControl::aiming`) with a gun drawn
//!   (`WeaponAnim::ready`) whose WEAP DNAM Sight FOV is above 0 narrows the player
//!   camera's field of view to that Sight FOV [documented: GECK wiki Weapons, Sight FOV is
//!   the field of view down the sights, 0 "essentially disables iron sights";
//!   docs/spec-notes/combat-data.md §1.1]. The zoom is the weapon's own: a lower Sight FOV
//!   zooms in further (the owner's playtest, 2026-10-16: the Varmint Rifle zooms in more
//!   than the Sturdy Caravan Shotgun).
//! - **Units** [hypothesis]: the Sight FOV is read like the FOV setting, the horizontal
//!   angle of a 4:3 view with the vertical angle kept at other aspects
//!   ([`vertical_fov`], docs/spec-notes/camera.md §3).
//! - **Timing** [design]: the field of view moves between the two over [`ZOOM_SECONDS`],
//!   smoothed at both ends; letting go of Block zooms back out at the same pace.
//! - **Reloads and jams** [design, #1642]: a reload or a jam holds the sights down
//!   (`Combat::player_sights_held_down`): the view zooms out (a scope goes at once) as
//!   its clip begins and zooms back in after it while Block is still held.
//! - The free camera, menus and melee weapons (which block) do not zoom; both points of
//!   view do. Whatever else sets the field of view (the console's SetCameraFOV,
//!   chargen) sets the unzoomed angle: a change this module did not make is taken as
//!   the new base. A conversation's zoom (`crate::dialogue_zoom`) lies over the angle and
//!   is not one.
//! - **Scopes** (docs/spec-notes/weapon-scopes.md §2): a scoped gun (WEAP Has Scope, or
//!   Scope from Mod with an Increase Zoom mod on) aimed in first person puts its scope up
//!   ([`Scope`]) at the start of the aim, the zoom running behind it (a 3D scope's lens at
//!   full zoom; [`scope_ready`], #6972); nvforever `scope_view.rs` draws the MOD3
//!   picture, the night vision and the sway, the arms rig and the crosshair go meanwhile.
//! - **The look while aiming** [design: owner 2026-11-15]: the Controls tab's Aim
//!   Sensitivity scales the mouse's and the right stick's turn by the zoom's own eased share
//!   ([`AimZoom::share`], `crate::player::aim_scale`): the chosen speed at the full zoom
//!   (down the sights, or a scope up), the unzoomed look with no zoom, in step between.

use bevy::prelude::*;

use crate::combat::{Combat, WeaponAnim};
use crate::control::PlayerControl;
use crate::free_cam::{vertical_fov, FreeCam};
use crate::{PlayState, PlayerCamera, PlaySet};
use fnv_sim::FormId;

/// Seconds from the unzoomed view to the full zoom and back [design: not captured].
pub const ZOOM_SECONDS: f32 = 0.25;

/// How far the view is zoomed in, and the angles it moves between.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct AimZoom {
    /// 0 unzoomed, 1 the weapon's Sight FOV.
    pub blend: f32,
    /// The view is zooming in (Block held with a gun that has a Sight FOV): true iron
    /// sights (nvforever `iron_sights.rs`) bring the gun up at their own pace meanwhile.
    pub aimed: bool,
    /// The weapon's Sight FOV as a vertical angle (radians), held while zooming out.
    pub sight: Option<f32>,
    /// The unzoomed vertical field of view (radians).
    base: Option<f32>,
    /// The share of the way to the Sight FOV the main view goes: 1, or [`LENS_MAIN_SHARE`]
    /// while a 3D scope shows the zoom in its lens. Held while zooming out.
    main: f32,
    /// The vertical field of view this module last set.
    applied: Option<f32>,
    /// With movement inertia: the zoom's progress along the settling curve, the same curve
    /// and times as the aim clips' cross-over and the true iron sights (`crate::inertia`).
    settled: crate::ease::Settled,
    /// The zoom ran along the settling curve last frame (Smooth weapon animations on).
    settled_on: bool,
    /// The full zoom has been reported (smoke tests read the line).
    told: bool,
    /// How long the scope could have been up, seconds (the Scope Delay tweak).
    ready_for: f32,
    /// The wheel's share of a scope's Sight FOV under the Adjustable Scope Zoom tweak
    /// (0: none set, as 1); back to none when the scope goes down.
    scope_zoom: f32,
    /// The vertical field of view (radians) that [`AimZoom::pixel_velocity_scale`] tracks:
    /// identical to `applied` for iron sights, 2D scopes, and `no_sight_zoom`, while for 3D
    /// scopes it blends smoothly toward the lens's full `sight` FOV over the zoom so
    /// sensitivity does not jump when the lens comes up (including across Scope Delay).
    sensitivity_fov: Option<f32>,
}

/// With a 3D scope (`Scope3d`) the main view goes only this share of the way to the
/// Sight FOV; the lens shows the full zoom [design: test version, docs/design/scope-3d-lens.md §4.1].
pub const LENS_MAIN_SHARE: f32 = 0.2;

/// What a wheel notch multiplies a scope's field of view by under the Adjustable Scope
/// Zoom tweak (up divides) [design: docs/design/tweaks.md].
const SCOPE_WHEEL_STEP: f32 = 1.1;

impl AimZoom {
    /// The unzoomed vertical field of view (radians), once known.
    pub fn base(&self) -> Option<f32> {
        self.base
    }

    /// How far the view is zoomed for the aim, eased as the field of view moves
    /// ([`zoom_share`] of [`AimZoom::blend`]): 0 unzoomed, 1 at the full zoom. The look's
    /// Aim Sensitivity follows it (`crate::player::aim_scale`).
    pub fn share(&self) -> f32 {
        zoom_share(self.blend)
    }

    /// Angular sensitivity multiplier matching dead-center pixel velocity to unzoomed hipfire
    /// (Monitor Distance 0%): `tan(current_vfov / 2) / tan(base_vfov / 2)`.
    ///
    /// Follows `sensitivity_fov` (which matches `applied` for iron sights, 2D scopes,
    /// `no_sight_zoom`, and `scope_wheel_zoom`, and blends smoothly toward the lens's full
    /// `sight` FOV across the zoom for 3D scopes).
    pub fn pixel_velocity_scale(&self) -> f32 {
        if self.blend <= 0.0 {
            return 1.0;
        }
        let Some(base) = self.base.filter(|&b| b.is_finite() && b > 1e-4 && b < std::f32::consts::PI - 1e-4) else {
            return 1.0;
        };
        let current = self.sensitivity_fov.or(self.applied).or_else(|| self.sight.map(|s| zoomed_fov(base, s, self.blend)));
        let Some(fov) = current.filter(|&f| f.is_finite() && f > 1e-4 && f < std::f32::consts::PI - 1e-4) else {
            return 1.0;
        };
        (fov * 0.5).tan() / (base * 0.5).tan()
    }
}

/// `blend` (0–1) eased in and out: the share of the way from the unzoomed field of view to
/// the zoomed one ([`zoomed_fov`]).
pub fn zoom_share(blend: f32) -> f32 {
    let b = blend.clamp(0.0, 1.0);
    b * b * (3.0 - 2.0 * b)
}

/// The field of view (vertical, radians) for `base`, the weapon's `sight` and `blend`
/// (0–1), eased in and out.
pub fn zoomed_fov(base: f32, sight: f32, blend: f32) -> f32 {
    base + (sight - base) * zoom_share(blend)
}

/// The `blend` at which the straight zoom has taken the view `share` of the way (by
/// halving; [`zoom_share`] only rises).
fn zoom_share_inv(share: f32) -> f32 {
    let share = share.clamp(0.0, 1.0);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if zoom_share(mid) < share {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// A scoped gun's scope may come up at `blend` ([`AimZoom::blend`]): the 2D picture at
/// once, the zoom to the Sight FOV running behind it, and a 3D scope's lens (the gun
/// still drawn, rising to the eye) once the zoom is full [hypothesis: the original's
/// timing is not measured, docs/handoff/observer-checks/6972-scope-overlay-timing.md;
/// docs/spec-notes/weapon-scopes.md §2].
pub fn scope_ready(lens_3d: bool, blend: f32) -> bool {
    !lens_3d || blend >= 1.0
}

/// The gun in hand is lined up with the eye down its sights (true iron sights, set by
/// nvforever `iron_sights.rs`): the crosshair is not drawn meanwhile (`crate::reticle`)
/// [design: the owner, 2026-10-20].
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct TrueSights(pub bool);


/// A night-vision scope is up now (whatever the player chose), for the flashlight's key
/// under the player's Night Vision Toggle tweak (`crate::flashlight`).
static NIGHT_SCOPE_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The player's choice under that tweak: 0 none yet, 1 on, 2 off.
static NIGHT_VISION_CHOICE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether a night-vision scope is up.
pub fn night_scope_up() -> bool {
    NIGHT_SCOPE_UP.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the player wants the scope's night vision: as last switched, else on unless
/// the tweak's Off Until Switched On is set.
pub fn night_vision_wanted(off_first: bool) -> bool {
    match NIGHT_VISION_CHOICE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => true,
        2 => false,
        _ => !off_first,
    }
}

/// Switch the scope's night vision (the tweak); whether it is on now.
pub fn switch_night_vision(off_first: bool) -> bool {
    let on = !night_vision_wanted(off_first);
    NIGHT_VISION_CHOICE.store(if on { 1 } else { 2 }, std::sync::atomic::Ordering::Relaxed);
    on
}

/// The weapon's scope is up (weapon-scopes.md §2): a scoped gun aimed in first person and
/// zoomed all the way to its Sight FOV.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct Scope {
    pub on: bool,
    /// The weapon, its scope's picture (WEAP MOD3) and whether it gives night vision, while
    /// on.
    pub weapon: Option<FormId>,
    pub model: Option<String>,
    pub night_vision: bool,
    /// The Sight FOV (degrees) zoomed to.
    pub sight_fov: f32,
    /// Shown in the first-person weapon's lens (a 3D scope, `Scope3d`) instead of the
    /// full-screen picture: the arms and the weapon stay drawn.
    pub lens_3d: bool,
}

/// 3D scopes (docs/design/scope-3d-lens.md, a test version): the zoomed world is drawn in
/// the lens of the first-person weapon's scope instead of the full-screen picture.
/// `on` is the settings switch; `lens` is set by nvforever while the first-person weapon
/// model has a known lens (the others keep the picture).
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct Scope3d {
    pub on: bool,
    pub lens: bool,
}

/// A 3D scope's sway (nvforever `scope_view.rs`, weapon-scopes.md §5): the gun, its lens
/// and the shots turn by it (radians, added to the heading and the pitch) while the view
/// stays still. Zero otherwise; the full-screen picture sways the view itself.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct LensSway {
    pub yaw: f32,
    pub pitch: f32,
}

impl LensSway {
    /// The direction (game space) a look along `heading`, `pitch` turns to.
    pub fn look_dir(&self, heading: f32, pitch: f32) -> [f32; 3] {
        crate::space::look_dir(heading + self.yaw, pitch + self.pitch)
    }
}

impl AimZoom {
    /// Zoomed all the way down the sights: `base` unzoomed, `sight` on the camera (tests).
    #[cfg(test)]
    pub(crate) fn down_the_sights(base: f32, sight: f32) -> AimZoom {
        AimZoom { blend: 1.0, aimed: true, sight: Some(sight), base: Some(base), main: 1.0, applied: Some(sight), told: true, ..AimZoom::default() }
    }
}

pub struct AimZoomPlugin;

impl Plugin for AimZoomPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AimZoom>().init_resource::<TrueSights>().init_resource::<Scope>().init_resource::<Scope3d>().init_resource::<LensSway>().add_systems(Update, zoom.in_set(PlaySet::Sync));
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn zoom(
    time: Res<Time<Real>>,
    state: Res<State<PlayState>>,
    control: Res<PlayerControl>,
    anim: Res<WeaponAnim>,
    combat: Option<Res<Combat>>,
    script: Option<Res<crate::script::ScriptState>>,
    (free, photo, vats, kill_cam): (Option<Res<FreeCam>>, Option<Res<crate::photo_mode::PhotoMode>>, Option<Res<crate::vats_mode::VatsMode>>, Option<Res<crate::kill_cam::KillCam>>),
    mut z: ResMut<AimZoom>,
    mut scope: ResMut<Scope>,
    lens: Res<Scope3d>,
    talk: Option<Res<crate::dialogue_zoom::DialogueZoom>>,
    inertia: Option<Res<crate::inertia::MovementInertia>>,
    mut cams: Query<&mut Projection, With<PlayerCamera>>,
    tweaks: Option<Res<crate::tweaks::TweakSettings>>,
    (consumed, fx): (Option<Res<crate::codemod_p2b::ControlConsumeState>>, Option<Res<crate::codemod_p3c::Phase3cBridge>>),
    scroll: Option<Res<bevy::input::mouse::AccumulatedMouseScroll>>,
) {
    let Ok(mut proj) = cams.single_mut() else { return };
    // Read first: a write every frame would mark the projection changed.
    let Projection::Perspective(p) = &*proj else { return };
    // Someone else set the field of view: that is the unzoomed angle now. What a
    // conversation's zoom or a VATS camera shot's FOV laid over it is not.
    let seen = kill_cam.as_deref().map_or(p.fov, |k| k.underlying(p.fov));
    let seen = talk.as_deref().map_or(seen, |t| t.underlying(seen));
    if z.applied != Some(seen) {
        z.base = Some(seen);
        z.applied = None;
    }
    let classic_vats = vats.as_deref().is_some_and(crate::vats_mode::VatsMode::classic_holds_aim);
    let playing = *state.get() == PlayState::Playing
        && !free.is_some_and(|f| f.on)
        && !photo.as_deref().is_some_and(|p| p.on)
        && !control.cinematic
        && !classic_vats;
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    // A reload or a jam holds the sights down (`combat::sights_held_down`): the zoom and a
    // scope go, and come back after it while Block is still held.
    let sight = combat.as_deref().filter(|c| !c.player_sights_held_down()).and_then(|c| c.sight_fov_with(game)).filter(|_| playing && control.aiming && control.weapon_out && anim.ready);
    // The player's tweak: the wheel zooms a scope in (up) and out, from half to double
    // its Sight FOV; set again each time the scope comes up [design: docs/design/tweaks.md].
    if !scope.on {
        z.scope_zoom = 0.0;
    } else if tweaks.as_ref().is_some_and(|t| t.scope_wheel_zoom) {
        let notches = scroll.as_ref().map_or(0.0, |s| s.delta.y);
        if notches != 0.0 && !consumed.is_some_and(|c| c.wheel_consumed(notches)) && !crate::quick_loot::holds_input() {
            z.scope_zoom = (if z.scope_zoom > 0.0 { z.scope_zoom } else { 1.0 } * SCOPE_WHEEL_STEP.powf(-notches)).clamp(0.5, 2.0);
        }
    }
    let wheel = if z.scope_zoom > 0.0 { z.scope_zoom } else { 1.0 };
    let sight = sight.map(|(w, deg)| (w, if scope.on { deg * wheel } else { deg }));
    if let Some((_, deg)) = sight {
        z.sight = Some(vertical_fov(deg));
    }
    z.aimed = sight.is_some();
    // The scope a scoped gun aimed in first person puts up (docs/spec-notes/weapon-scopes.md
    // §2, #6972): the picture from the start of the aim with the zoom running behind it (a
    // 3D scope's lens at the full zoom), down as soon as the aim is let go.
    let scoped = sight.filter(|_| !control.third_person_view()).and_then(|(w, deg)| {
        let scope = combat.as_deref()?.player_scope(w, game);
        let capable = scope.as_ref().is_some_and(|(_, night_vision)| *night_vision);
        // The player's Night Vision Toggle tweak can switch the scope's night vision off
        // [design: docs/design/tweaks.md].
        NIGHT_SCOPE_UP.store(capable, std::sync::atomic::Ordering::Relaxed);
        let (model, _) = scope?;
        let wanted = !tweaks.as_ref().is_some_and(|t| t.night_vision_toggle) || night_vision_wanted(tweaks.as_ref().is_some_and(|t| t.night_vision_off_first));
        Some(Scope { on: true, weapon: Some(w), model: Some(model), night_vision: capable && wanted, sight_fov: deg, lens_3d: lens.on && lens.lens })
    });
    // A 3D scope zooms the main view only a little, from the start of the aim.
    if let Some(s) = &scoped {
        z.main = if s.lens_3d || fx.is_some_and(|b| b.suppress_vanilla_scope()) { LENS_MAIN_SHARE } else { 1.0 };
    } else if tweaks.as_ref().is_some_and(|t| t.no_sight_zoom) {
        // The player's tweak: iron sights do not zoom [design: docs/design/tweaks.md].
        z.main = 0.0;
    } else if sight.is_some() || z.main == 0.0 {
        z.main = 1.0;
    }
    // The player's tweak times a scope's zoom its own way [design: docs/design/tweaks.md]:
    // a share of whichever time the zoom takes (the game's, or Weapon Handling's).
    let scope_time = if scoped.is_some() { tweaks.as_ref().map_or(1.0, |t| t.scope_zoom_time).max(0.1) } else { 1.0 };
    let was = z.blend;
    // With smooth weapon animations the zoom runs along the settling curve over the aim's
    // times; without, straight over ZOOM_SECONDS and eased by `zoomed_fov`.
    // Smooth weapon animations switched on or off part-way through a zoom: the other way
    // goes on from where the view is, instead of from the start (review, 2026-11-15).
    // Photo mode holds the zoom where it opened: it closes on the view it opened on.
    let held = photo.as_deref().is_some_and(|p| p.on);
    let settled = if held {
        z.settled_on.then(|| z.settled.value())
    } else {
        inertia.as_deref().filter(|i| i.smooth_hands()).map(|i| {
            if !z.settled_on {
                let at = zoom_share(z.blend);
                z.settled.place(at, sight.is_some());
            }
            // Weapon Handling's pace (heavier weapons come up slower), else the game's.
            let v = z.settled.step(sight.is_some(), time.delta_secs().min(0.25), i.aim_seconds(true) * scope_time, i.aim_seconds(false) * scope_time);
            // `blend` stays the progress the rest reads: 1 only when fully in, 0 only when out.
            z.blend = if z.settled.is_up() { 1.0 } else if z.settled.is_down() { 0.0 } else { v.clamp(1e-4, 1.0 - 1e-4) };
            v
        })
    };
    if !held && settled.is_none() {
        if z.settled_on {
            z.blend = zoom_share_inv(z.settled.value());
        }
        // Weapon Handling's pace for the straight zoom too, else the game's.
        let seconds = inertia.as_deref().filter(|i| i.handles()).map_or(ZOOM_SECONDS, |i| i.aim_seconds(sight.is_some())) * scope_time;
        let step = time.delta_secs().min(0.25) / seconds;
        z.blend = if sight.is_some() { (z.blend + step).min(1.0) } else { (z.blend - step).max(0.0) };
    }
    if !held {
        z.settled_on = settled.is_some();
    }
    // The player's tweak holds the scope back a while after it would come up [design:
    // docs/design/tweaks.md].
    let ready = scoped.as_ref().is_some_and(|s| scope_ready(s.lens_3d, z.blend));
    z.ready_for = if ready { z.ready_for + time.delta_secs().min(0.25) } else { 0.0 };
    let delay = tweaks.as_ref().map_or(0.0, |t| t.scope_delay_ms) / 1000.0;
    let scoped = scoped.filter(|_| ready && (delay <= 0.0 || z.ready_for >= delay)).unwrap_or_default();
    if scoped != *scope {
        if scoped.on && (scope.weapon != scoped.weapon || !scope.on) {
            let edid = combat.as_deref().and_then(|c| c.forms.weapons.get(&scoped.weapon?)).and_then(|ws| ws.edid.clone()).unwrap_or_else(|| "?".into());
            info!(
                "scope: {edid} ({}) up: {}, sight FOV {:.1}°, {}",
                scoped.weapon.map_or_else(String::new, |w| w.to_string()),
                scoped.model.as_deref().unwrap_or("?"),
                scoped.sight_fov,
                if scoped.night_vision { "a night-vision scope" } else { "a plain scope" }
            );
            if scoped.lens_3d {
                info!("scope: shown in the weapon's lens (3D scope), the main view zoomed {LENS_MAIN_SHARE} of the way");
            }
        } else if !scoped.on && scope.on {
            info!("scope: down");
        }
        *scope = scoped;
    }
    if was == 0.0 && z.blend == 0.0 {
        return;
    }
    let (Some(base), Some(target)) = (z.base, z.sight) else { return };
    let goal = base + (target - base) * z.main;
    let fov = match settled {
        Some(v) => base + (goal - base) * v,
        None => zoomed_fov(base, goal, z.blend),
    };
    if let Projection::Perspective(p) = &mut *proj {
        p.fov = fov;
    }
    z.applied = Some(fov);
    z.sensitivity_fov = Some(if z.main == 0.0 {
        base
    } else if z.main == 1.0 {
        fov
    } else {
        match settled {
            Some(v) => base + (target - base) * v,
            None => zoomed_fov(base, target, z.blend),
        }
    });
    if z.blend == 1.0 && !z.told {
        z.told = true;
        if let Some((w, deg)) = sight {
            let edid = combat.as_deref().and_then(|c| c.forms.weapons.get(&w)).and_then(|ws| ws.edid.as_deref()).unwrap_or("?");
            info!("aim zoom: {edid} ({w}) sight FOV {deg:.1}° (vertical {:.1}°, unzoomed {:.1}°)", target.to_degrees(), base.to_degrees());
        }
    } else if z.blend == 0.0 {
        z.told = false;
        z.sight = None;
        z.main = 1.0;
        z.sensitivity_fov = None;
        info!("aim zoom: back to the unzoomed view (vertical {:.1}°)", base.to_degrees());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zoom_eases_from_the_base_to_the_sights() {
        let (base, sight) = (vertical_fov(75.0), vertical_fov(55.0));
        assert_eq!(zoomed_fov(base, sight, 0.0), base);
        assert!((zoomed_fov(base, sight, 1.0) - sight).abs() < 1e-6);
        assert!((zoomed_fov(base, sight, 0.5) - (base + sight) / 2.0).abs() < 1e-6);
        // Slow at the ends: the first tenth covers less than a tenth of the way.
        assert!(base - zoomed_fov(base, sight, 0.1) < (base - sight) * 0.1);
    }

    #[test]
    fn a_zoom_changing_curves_part_way_goes_on_from_where_it_is() {
        // Straight to the settling curve: the same share of the way, either direction.
        for (blend, up) in [(0.3, true), (0.8, false), (1.0, true), (0.0, false)] {
            let mut s = crate::ease::Settled::default();
            s.place(zoom_share(blend), up);
            assert!((s.value() - zoom_share(blend)).abs() < 1e-4, "{blend} {up}: {}", s.value());
        }
        // And back: the straight zoom's blend for the share the settling curve had.
        for share in [0.0, 0.2, 0.5, 0.93, 1.0] {
            assert!((zoom_share(zoom_share_inv(share)) - share).abs() < 1e-4, "{share}");
        }
    }

    #[test]
    fn a_lower_sight_fov_zooms_further() {
        assert!(vertical_fov(40.0) < vertical_fov(60.0));
    }

    /// A scoped gun aimed (Block) in first person, frames of 50 ms.
    fn scoped_app(lens_3d: bool) -> App {
        let gun = FormId(7);
        let mut combat = Combat::for_test_sighted_gun(gun, 35.0);
        let stats = combat.forms.weapons.get_mut(&gun).unwrap();
        stats.scope_nif = Some("fixture-scope.nif".into());
        stats.flags = vec!["Has Scope".into()];
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(PlayState::Playing)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50)))
            .init_resource::<AimZoom>()
            .init_resource::<Scope>()
            .insert_resource(Scope3d { on: lens_3d, lens: lens_3d })
            .insert_resource(combat)
            .insert_resource(WeaponAnim { ready: true, ..default() })
            .insert_resource(PlayerControl { weapon_out: true, aiming: true, ..default() })
            .add_systems(Update, zoom);
        app.world_mut().spawn((PlayerCamera, Projection::Perspective(PerspectiveProjection { fov: vertical_fov(75.0), ..default() })));
        app
    }

    #[test]
    fn a_scope_comes_up_at_the_start_of_the_aim_and_the_zoom_runs_behind_it() {
        // #6972: the picture at once, not after the 0.25 s zoom.
        let mut app = scoped_app(false);
        app.update();
        app.update();
        let blend = app.world().resource::<AimZoom>().blend;
        assert!(blend > 0.0 && blend < 1.0, "{blend}");
        assert!(app.world().resource::<Scope>().on);
        // The zoom goes on to the Sight FOV behind the picture.
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(app.world().resource::<AimZoom>().blend, 1.0);
        assert!(app.world().resource::<Scope>().on);
        // Letting go of Block takes it down at once.
        app.world_mut().resource_mut::<PlayerControl>().aiming = false;
        app.update();
        assert!(!app.world().resource::<Scope>().on);
    }

    #[test]
    fn a_3d_scope_lens_waits_for_the_full_zoom() {
        let mut app = scoped_app(true);
        app.update();
        app.update();
        assert!(app.world().resource::<AimZoom>().blend < 1.0);
        assert!(!app.world().resource::<Scope>().on);
        for _ in 0..10 {
            app.update();
        }
        assert!(app.world().resource::<Scope>().on);
        assert!(scope_ready(false, 0.0) && !scope_ready(true, 0.5) && scope_ready(true, 1.0));
    }

    #[test]
    fn classic_vats_playback_does_not_trigger_sight_zoom() {
        use crate::vats_mode::{Phase, VatsMode};
        let base = vertical_fov(75.0);
        let combat = Combat::for_test_sighted_gun(FormId(5), 55.0);

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(PlayState::Playing)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50)))
            .init_resource::<AimZoom>()
            .init_resource::<Scope>()
            .init_resource::<Scope3d>()
            .insert_resource(combat)
            .insert_resource(WeaponAnim { ready: true, ..default() })
            .insert_resource(PlayerControl { weapon_out: true, aiming: true, cinematic: false, ..default() })
            .insert_resource(VatsMode::for_test_classic(Phase::Firing, None))
            .add_systems(Update, zoom);
        let cam = app.world_mut().spawn((PlayerCamera, Projection::Perspective(PerspectiveProjection { fov: base, ..default() }))).id();

        // Frame 1 of Classic VATS playback (before kill_cam sets control.cinematic = true):
        // control.aiming is true for animation clips, yet sight zoom must not flash.
        app.update();
        app.update();
        assert!(!app.world().resource::<AimZoom>().aimed);
        assert_eq!(app.world().resource::<AimZoom>().blend, 0.0);
        let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
        assert_eq!(p.fov, base);

        // On the exit frame of Classic VATS playback, read_keys ran while still Firing
        // (leaving control.aiming = true) before update called end() and kill_cam cleared
        // cinematic: sight zoom must still not flicker for that frame.
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_classic_exit();
        app.update();
        assert!(!app.world().resource::<AimZoom>().aimed);
        assert_eq!(app.world().resource::<AimZoom>().blend, 0.0);
        let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
        assert_eq!(p.fov, base);

        // Dead Eye first-person aim-hold still zooms when not cinematic.
        *app.world_mut().resource_mut::<VatsMode>() = VatsMode::for_test_dead_eye(Phase::Firing);
        app.update();
        assert!(app.world().resource::<AimZoom>().aimed);
        assert!(app.world().resource::<AimZoom>().blend > 0.0);

        // Once a cinematic camera takes over, sight zoom drops off.
        app.world_mut().resource_mut::<PlayerControl>().cinematic = true;
        app.update();
        assert!(!app.world().resource::<AimZoom>().aimed);
    }

    #[test]
    fn pixel_velocity_scale_uses_monitor_distance_zero_across_fovs() {
        assert_eq!(AimZoom::default().pixel_velocity_scale(), 1.0);
        for base_deg in [75.0_f32, 90.0, 105.0] {
            let base = vertical_fov(base_deg);
            for sight_deg in [55.0_f32, 30.0, 15.0] {
                let sight = vertical_fov(sight_deg);
                let unzoomed = AimZoom { blend: 0.0, base: Some(base), sight: Some(sight), applied: Some(base), ..default() };
                assert_eq!(unzoomed.pixel_velocity_scale(), 1.0);

                let z = AimZoom::down_the_sights(base, sight);
                let expected = (sight * 0.5).tan() / (base * 0.5).tan();
                let got = z.pixel_velocity_scale();
                assert!((got - expected).abs() < 1e-6, "base {base_deg} sight {sight_deg}: {got} vs {expected}");
                // Dead-center pixel velocity: scale / tan(sight/2) == 1 / tan(base/2).
                let hip_vel = 1.0 / (base * 0.5).tan();
                let ads_vel = got / (sight * 0.5).tan();
                assert!((ads_vel - hip_vel).abs() < 1e-5, "{ads_vel} vs {hip_vel}");
            }
        }
    }

    #[test]
    fn pixel_velocity_scale_tracks_scope_wheel_zoom_and_no_sight_zoom_and_3d_lens() {
        use bevy::input::mouse::AccumulatedMouseScroll;
        let base = vertical_fov(75.0);
        let base_sight_deg = 20.0;
        let tweaks = crate::tweaks::TweakSettings { scope_wheel_zoom: true, ..default() };

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(PlayState::Playing)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50)))
            .init_resource::<AimZoom>()
            .init_resource::<Scope>()
            .init_resource::<Scope3d>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(tweaks)
            .insert_resource(Combat::for_test_scoped_gun(FormId(5), base_sight_deg))
            .insert_resource(WeaponAnim { ready: true, ..default() })
            .insert_resource(PlayerControl { weapon_out: true, aiming: true, cinematic: false, ..default() })
            .add_systems(Update, zoom);
        let cam = app.world_mut().spawn((PlayerCamera, Projection::Perspective(PerspectiveProjection { fov: base, ..default() }))).id();

        // Frame 1 initializes Bevy's clock; frame 2 steps 50 ms into the zoom transition.
        app.update();
        app.update();
        {
            let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
            let z = app.world().resource::<AimZoom>();
            assert!(z.blend > 0.0 && z.blend < 1.0, "blend={}", z.blend);
            let expected = (p.fov * 0.5).tan() / (base * 0.5).tan();
            assert!((z.pixel_velocity_scale() - expected).abs() < 1e-6);
        }

        // Reach full zoom so the scope comes up.
        for _ in 0..8 {
            app.update();
        }
        assert!(app.world().resource::<Scope>().on);
        let full_fov = {
            let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
            p.fov
        };
        assert!((full_fov - vertical_fov(base_sight_deg)).abs() < 1e-5);

        // Scroll up 3 notches: zoom further in; scale decreases proportionally.
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = 3.0;
        app.update();
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = 0.0;
        let in_fov = {
            let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
            let z = app.world().resource::<AimZoom>();
            let expected = (p.fov * 0.5).tan() / (base * 0.5).tan();
            assert!((z.pixel_velocity_scale() - expected).abs() < 1e-6);
            assert!(z.pixel_velocity_scale() < (full_fov * 0.5).tan() / (base * 0.5).tan());
            p.fov
        };

        // Clamp zoom in to 0.5x Sight FOV.
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = 20.0;
        app.update();
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = 0.0;
        {
            let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
            assert!((p.fov - vertical_fov(base_sight_deg * 0.5)).abs() < 1e-5);
            let z = app.world().resource::<AimZoom>();
            let expected = (p.fov * 0.5).tan() / (base * 0.5).tan();
            assert!((z.pixel_velocity_scale() - expected).abs() < 1e-6);
        }

        // Scroll down to clamp 2.0x Sight FOV (wider than base scope FOV).
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = -30.0;
        app.update();
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = 0.0;
        {
            let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
            assert!((p.fov - vertical_fov(base_sight_deg * 2.0)).abs() < 1e-5);
            let z = app.world().resource::<AimZoom>();
            let expected = (p.fov * 0.5).tan() / (base * 0.5).tan();
            assert!((z.pixel_velocity_scale() - expected).abs() < 1e-6);
            assert!(p.fov > in_fov);
        }

        // 3D scope lens: main camera only zooms LENS_MAIN_SHARE, while pixel velocity matches
        // the lens's sight FOV (including wheel zoom).
        *app.world_mut().resource_mut::<Scope3d>() = Scope3d { on: true, lens: true };
        app.update();
        {
            assert!(app.world().resource::<Scope>().lens_3d);
            let z = app.world().resource::<AimZoom>();
            let expected = (vertical_fov(base_sight_deg * 2.0) * 0.5).tan() / (base * 0.5).tan();
            assert!((z.pixel_velocity_scale() - expected).abs() < 1e-5);
        }
        *app.world_mut().resource_mut::<Scope3d>() = Scope3d::default();

        // With `no_sight_zoom` on an iron-sighted gun, applied stays at base so scale stays 1.0.
        *app.world_mut().resource_mut::<Combat>() = Combat::for_test_sighted_gun(FormId(6), 55.0);
        app.world_mut().resource_mut::<crate::tweaks::TweakSettings>().no_sight_zoom = true;
        app.update();
        {
            let z = app.world().resource::<AimZoom>();
            assert!((z.pixel_velocity_scale() - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn pixel_velocity_scale_blends_smoothly_into_3d_scope_across_delay() {
        let base = vertical_fov(75.0);
        let sight_deg = 20.0;
        let sight = vertical_fov(sight_deg);

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_state(PlayState::Playing)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(50)))
            .init_resource::<AimZoom>()
            .init_resource::<Scope>()
            .insert_resource(Scope3d { on: true, lens: true })
            .insert_resource(crate::tweaks::TweakSettings { scope_delay_ms: 150.0, ..default() })
            .insert_resource(Combat::for_test_scoped_gun(FormId(5), sight_deg))
            .insert_resource(WeaponAnim { ready: true, ..default() })
            .insert_resource(PlayerControl { weapon_out: true, aiming: true, cinematic: false, ..default() })
            .add_systems(Update, zoom);
        let cam = app.world_mut().spawn((PlayerCamera, Projection::Perspective(PerspectiveProjection { fov: base, ..default() }))).id();

        // Frame 1 initializes clock; frame 2 is mid-zoom before the 3D lens comes up.
        app.update();
        app.update();
        {
            let Projection::Perspective(p) = app.world().get::<Projection>(cam).unwrap() else { panic!() };
            let z = app.world().resource::<AimZoom>();
            assert!(!app.world().resource::<Scope>().on);
            assert!(z.blend > 0.0 && z.blend < 1.0, "blend={}", z.blend);
            // Main camera only zoomed LENS_MAIN_SHARE of the way, but sensitivity blends
            // toward the full lens sight FOV so there is no step when the lens appears.
            let main_scale = (p.fov * 0.5).tan() / (base * 0.5).tan();
            let expected = (zoomed_fov(base, sight, z.blend) * 0.5).tan() / (base * 0.5).tan();
            assert!((z.pixel_velocity_scale() - expected).abs() < 1e-6);
            assert!(z.pixel_velocity_scale() < main_scale);
        }

        // Reach full zoom while still inside Scope Delay (lens not yet up).
        while app.world().resource::<AimZoom>().blend < 1.0 {
            app.update();
        }
        assert!(!app.world().resource::<Scope>().on, "Scope Delay still holds the lens back");
        let scale_during_delay = app.world().resource::<AimZoom>().pixel_velocity_scale();
        let full_expected = (sight * 0.5).tan() / (base * 0.5).tan();
        assert!((scale_during_delay - full_expected).abs() < 1e-6);

        // Advance past Scope Delay so the 3D lens comes up: no jump in sensitivity.
        for _ in 0..5 {
            app.update();
        }
        assert!(app.world().resource::<Scope>().lens_3d);
        let scale_with_lens = app.world().resource::<AimZoom>().pixel_velocity_scale();
        assert!((scale_with_lens - scale_during_delay).abs() < 1e-6);
    }
}
