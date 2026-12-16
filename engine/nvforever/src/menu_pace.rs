//! Menu pacing (#7873): while a menu holds the game, frames come no faster than play's did
//! just before it opened, at least [`FLOOR_FPS`], and never faster than the screen refreshes.
//!
//! **Why** [observed 2026-12-13, #7873: `--log-frame-times` with the menus' test aids in
//! Goodsprings and the General Store, this pacing off (`NVF_MENU_PACE=0`) and on in one batch,
//! and `nvidia-smi` once a second]: a menu's frame costs the GPU about what a frame of play
//! does. The world is still drawn behind it; behind the Pip-Boy its blur adds 0.3 ms a frame at
//! 4x MSAA, 0.5-0.7 ms at 8x, and the arm hides part of the world (2.51 ms a frame in play,
//! 2.55 behind the Pip-Boy). With the game's logic held, though, the processor's part of a
//! frame shrinks and frames came faster than in play: 139 -> 194 fps behind barter, 123 -> 145
//! in a conversation, 111 -> 122 behind the Pip-Boy with its sharp screen, 32 -> 64 behind the
//! screen-menu Pip-Boy (vsync off, no cap). Under vsync the same happens wherever play runs
//! under the refresh rate. The GPU drew more frames of a world standing still: with the
//! owner's settings and vsync off it drew 108 W behind the Pip-Boy against 103 W in play;
//! held, 93 W against play's 150 W.
//!
//! **What it holds** [design]: the frame limiter (`frame_pace::wait_for_cap`) keeps the lower
//! of its own cap and this one while a menu is open: the frame rate of play over about the last
//! second before the menu opened ([`PlayRate`]), rounded up, at least [`FLOOR_FPS`], and at
//! most the screen's refresh rate when it is known (a frame beyond it is never shown whole). So
//! nothing on the screen moves at a lower rate than it did in play just before, and the GPU
//! draws no more frames than it did then (unless play ran under the floor).
//! With vertical sync a cap at or above the refresh rate is left to vsync, as the page's cap is
//! (`frame_pace::own_cap`): two limiters at about one rate only queue frames.
//!
//! **Which menus**: every state but play and the loading screen (the Pip-Boy, the screen
//! menu, barter, containers and the other tile menus, conversations), the pause menu, and the
//! main menu (no play before it: the refresh rate, or [`NO_PLAY_FPS`] when it is not known). The
//! live Pip-Boy (the glance) keeps the game going and is play.
//!
//! Log: `menu pace: at most <n> fps in the menu (play ran at <m> fps)` as a menu opens with a
//! cap, `menu pace: off after <s> s in the menu at <f> fps, <p>% of its cap` as play takes
//! over again (the frames counted from the frame after the cap was set). Test aid
//! `NVF_MENU_PACE=0`: no menu pacing, for comparisons.

use crate::frame_pace::{FramePace, Refresh};
use bevy::prelude::*;
use nvf_play::PlayState;

/// The fewest frames a second a menu is held to, whatever play ran at [design: the lowest cap
/// the settings page offers, `frame_pace::CAPS`; a menu after a slow stretch of play is no
/// slower than that play was, and a higher floor would draw more frames than play did, which
/// is what #7873 is about].
pub const FLOOR_FPS: u32 = 30;

/// A menu's cap with no play before it (the main menu at the start) and no refresh rate known
/// [design: the usual display rate].
pub const NO_PLAY_FPS: u32 = 60;

/// How quickly the play rate follows the frames, seconds [design: about the last second of
/// play counts most, so a menu opened after a hitch is not held to it].
const FOLLOW_SECS: f64 = 1.0;

/// A frame longer than this is a hitch or a stall (a load, the window dragged) and is not
/// counted in the play rate.
const LONGEST_FRAME_SECS: f64 = 0.25;

/// The mean frame time of play, followed over about [`FOLLOW_SECS`]; `None` before any.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlayRate(Option<f64>);

impl PlayRate {
    /// Count one frame of play `dt` seconds long.
    fn add(&mut self, dt: f64) {
        if !(dt > 0.0 && dt <= LONGEST_FRAME_SECS) {
            return;
        }
        self.0 = Some(match self.0 {
            None => dt,
            Some(mean) => {
                let k = 1.0 - (-dt / FOLLOW_SECS).exp();
                mean + (dt - mean) * k
            }
        });
    }

    /// Frames a second of play, if any were counted.
    fn fps(&self) -> Option<f64> {
        self.0.map(|mean| 1.0 / mean)
    }
}

/// The menu's cap the limiter keeps now (0: none, in play).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuCap(pub u32);

/// The frames and real seconds since the menu's cap was set, for the line as it ends.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
struct MenuFrames {
    frames: u32,
    secs: f64,
}

/// The menu's frame rate as a share of its cap, in hundredths, rounded (for the log line).
fn share_of_cap(frames: u32, secs: f64, cap: u32) -> u32 {
    if secs <= 0.0 || cap == 0 {
        return 0;
    }
    (f64::from(frames) / secs / f64::from(cap) * 100.0).round() as u32
}

/// `NVF_MENU_PACE=0`: no menu pacing (a test aid for comparisons).
static OFF: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("NVF_MENU_PACE").is_ok_and(|v| v.trim() == "0"));

/// Whether the frames now are a menu's that holds the game (module notes): any state but
/// `Playing` and `Loading`, the pause menu, or the main menu.
pub(crate) fn in_menu(state: Option<PlayState>, paused: bool, main_menu: bool) -> bool {
    paused || main_menu || matches!(state, Some(PlayState::Menu | PlayState::Dialogue))
}

/// The menu's cap (module notes): play's rate rounded up, at least [`FLOOR_FPS`], at most the
/// refresh rate (`refresh_hz`) when known; without a play rate, the refresh rate or
/// [`NO_PLAY_FPS`].
/// Under vertical sync (`vsync`) a cap at or above the refresh rate is vsync's, and 0 here.
pub(crate) fn menu_cap(play_fps: Option<f64>, refresh_hz: Option<u32>, vsync: bool) -> u32 {
    let refresh = refresh_hz.filter(|&hz| hz >= 30);
    let floor = refresh.map_or(FLOOR_FPS, |hz| FLOOR_FPS.min(hz));
    let cap = match play_fps.filter(|f| f.is_finite() && *f > 0.0) {
        // A hair under, so a rate a float's error over a whole number is not raised by one.
        Some(fps) => ((fps - 1e-6).ceil() as u32).max(floor),
        None => refresh.unwrap_or(NO_PLAY_FPS),
    };
    match refresh {
        Some(hz) if vsync && cap >= hz => 0,
        Some(hz) => cap.min(hz),
        None => cap,
    }
}

/// Follow play's frame rate, and set the menu's cap while a menu is open.
#[allow(clippy::too_many_arguments)]
fn follow(
    time: Res<Time<Real>>,
    state: Option<Res<State<PlayState>>>,
    paused: Option<Res<nvf_play::pause::Paused>>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    pace: Res<FramePace>,
    refresh: Res<Refresh>,
    dlssg: Option<Res<crate::frame_gen::DlssgRequest>>,
    mut rate: ResMut<PlayRate>,
    mut cap: ResMut<MenuCap>,
    mut counted: ResMut<MenuFrames>,
) {
    let state = state.map(|s| *s.get());
    let menu = in_menu(state, paused.is_some_and(|p| p.0), main_menu.is_some_and(|m| m.open));
    let now = if !menu || *OFF {
        if state == Some(PlayState::Playing) && !menu {
            rate.add(time.delta_secs_f64());
        }
        0
    } else {
        let vsync = pace.presents_vsync(dlssg.is_some_and(|r| r.on));
        menu_cap(rate.fps(), refresh.millihertz.map(|m| (m + 500) / 1000), vsync)
    };
    if cap.0 > 0 && now == cap.0 {
        counted.frames += 1;
        counted.secs += time.delta_secs_f64();
    }
    if cap.0 != now {
        if cap.0 > 0 {
            let c = *counted;
            let fps = if c.secs > 0.0 { f64::from(c.frames) / c.secs } else { 0.0 };
            info!("menu pace: off after {:.1} s in the menu at {fps:.0} fps, {}% of its cap", c.secs, share_of_cap(c.frames, c.secs, cap.0));
        }
        if now > 0 {
            let play = rate.fps().map_or("not measured".to_string(), |f| format!("{f:.0} fps"));
            info!("menu pace: at most {now} fps in the menu (play ran at {play})");
        }
        *counted = MenuFrames::default();
        cap.0 = now;
    }
}

pub struct MenuPacePlugin;

impl Plugin for MenuPacePlugin {
    fn build(&self, app: &mut App) {
        // In `Last`, before the limiter there (`frame_pace::cap_rate`) and the hand-off it waits
        // after, so this frame's menu state holds this frame.
        app.init_resource::<PlayRate>().init_resource::<MenuCap>().init_resource::<MenuFrames>().add_systems(Last, follow.before(crate::frame_pace::cap_rate));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_pace::DisplaySync;

    #[test]
    fn a_menu_is_held_to_plays_rate_rounded_up() {
        assert_eq!(menu_cap(Some(96.2), None, false), 97);
        assert_eq!(menu_cap(Some(96.2), Some(144), false), 97);
    }

    #[test]
    fn never_under_the_floor_nor_over_the_refresh_rate() {
        assert_eq!(menu_cap(Some(35.0), Some(144), false), 35);
        assert_eq!(menu_cap(Some(20.0), Some(144), false), FLOOR_FPS);
        assert_eq!(menu_cap(Some(700.0), Some(144), false), 144);
        assert_eq!(menu_cap(Some(700.0), None, false), 700);
        assert_eq!(menu_cap(Some(30.0), Some(50), false), 30);
    }

    #[test]
    fn without_play_the_refresh_rate_or_the_floor() {
        assert_eq!(menu_cap(None, Some(144), false), 144);
        assert_eq!(menu_cap(None, None, false), NO_PLAY_FPS);
    }

    #[test]
    fn vsync_keeps_what_is_at_the_refresh_rate() {
        assert_eq!(menu_cap(Some(700.0), Some(144), true), 0);
        assert_eq!(menu_cap(Some(144.0), Some(144), true), 0);
        assert_eq!(menu_cap(Some(90.4), Some(144), true), 91);
    }

    #[test]
    fn the_share_of_the_cap() {
        assert_eq!(share_of_cap(600, 10.0, 60), 100);
        assert_eq!(share_of_cap(300, 10.0, 60), 50);
        assert_eq!(share_of_cap(10, 0.0, 60), 0);
        assert_eq!(share_of_cap(10, 1.0, 0), 0);
    }

    #[test]
    fn menus_are_every_state_but_play_and_loading() {
        assert!(!in_menu(Some(PlayState::Playing), false, false));
        assert!(!in_menu(Some(PlayState::Loading), false, false));
        assert!(in_menu(Some(PlayState::Menu), false, false));
        assert!(in_menu(Some(PlayState::Dialogue), false, false));
        assert!(in_menu(Some(PlayState::Playing), true, false));
        assert!(in_menu(Some(PlayState::Playing), false, true));
        assert!(in_menu(None, false, true));
    }

    #[test]
    fn the_play_rate_follows_the_last_second_and_leaves_out_stalls() {
        let mut r = PlayRate::default();
        assert_eq!(r.fps(), None);
        for _ in 0..200 {
            r.add(0.01);
        }
        assert!((r.fps().unwrap() - 100.0).abs() < 0.01);
        r.add(2.0);
        assert!((r.fps().unwrap() - 100.0).abs() < 0.01, "a stall is not counted");
        // A second at 50 fps moves it most of the way.
        for _ in 0..50 {
            r.add(0.02);
        }
        let fps = r.fps().unwrap();
        assert!(fps < 65.0 && fps > 50.0, "{fps}");
    }

    #[test]
    fn the_cap_follows_the_menus_in_an_app() {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_resource(Time::<Real>::default())
            .insert_resource(FramePace { sync: DisplaySync::Off, cap: 0 })
            .insert_resource(Refresh { millihertz: Some(144_000), vrr_cap: 0 })
            .init_state::<PlayState>()
            .insert_resource(PlayRate(Some(1.0 / 96.0)))
            .add_plugins(MenuPacePlugin);
        app.update();
        assert_eq!(app.world().resource::<MenuCap>().0, 0);
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Menu);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<MenuCap>().0, 96);
        app.world_mut().resource_mut::<NextState<PlayState>>().set(PlayState::Playing);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<MenuCap>().0, 0);
    }
}
