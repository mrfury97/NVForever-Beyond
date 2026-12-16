//! Sharp Pip-Boy screen (#6619): while the Pip-Boy is up on the arm, the world camera draws
//! at the window's own resolution, so the menus on the model's screen are not drawn below it
//! and stretched back by the upscaler. Off by default; an improvement over the original,
//! which has no upscaler [documented: the issue; the original's renderer draws at the
//! window's size].
//!
//! Why the whole view and not the screen's image alone [design]:
//! - The menus' image (`nvf_play::pipboy::TARGET`, 1280 x 960) does not depend on the render
//!   scale: it is already as large as the screen's footprint in the window or larger. What
//!   softens the text is the world camera sampling the model's screen at the upscaler's
//!   render size, then the temporal upscaler stretching and accumulating that (the text
//!   ghosts on a scrolled list). A larger image would change nothing.
//! - The jitter and the history are the camera's, not a shape's: there is no keeping one
//!   shape out of them in the same view.
//! - Drawing the screen again after the upscale (a second camera, or a pass over the screen's
//!   marked pixels) would have to repeat the screen's whole colour path (the tint, the glare
//!   added over it, the page change's look, the tone map under the eye adaptation's exposure)
//!   outside the view that owns it, and keep the two in step.
//! - The game stands still behind the full Pip-Boy, so drawing the view at the window's size
//!   for that while costs frame rate where it matters least. The temporal upscalers keep
//!   running, at their Native AA mode (DLAA, FSR Native AA, SGSR 2 at 1:1), so the edges stay
//!   smoothed; the plain render scale (`scale.rs`) stands aside.
//!
//! When: the Pip-Boy raised or up with its screen on the model, and not the live glance
//! (the game runs on behind that) nor the hidden warm-up raise. The screen menu
//! (`Frame::Screen`) is interface already, drawn at the window's size. The switch is a change
//! of quality, so the upscaler's history starts again on the raise and on the lowering
//! (`prep::UpscaleCamera::cut_from`).

use bevy::prelude::*;
use nvf_play::pipboy::{Phase, PipBoy, PipBoyScreen};

use super::prep::UpscaleSettings;
use super::UpscaleQuality;

/// The Sharp Pip-Boy screen row's settings key (`settings.rs`).
pub(crate) const KEY: &str = "pipboy-native-res";

/// The Sharp Pip-Boy screen row (`settings.rs`), off by default [design: the issue asks for
/// an option, off by default]. The render world's extraction reads it (`prep::extract`).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipBoyNativeRes {
    pub on: bool,
}

/// Whether the world camera draws at the window's size now: the row on and the Pip-Boy's
/// screen on the arm, raised or up (module docs).
pub(crate) fn wanted(row_on: bool, pip: Option<&PipBoy>, screen: Option<&PipBoyScreen>) -> bool {
    row_on
        && screen.is_some_and(|screen| screen.on_model)
        && pip.is_some_and(|pip| !pip.live && pip.warming.is_none() && matches!(pip.phase, Phase::Raising | Phase::Up))
}

/// Says when the view goes to the window's size and back, once per change (for a check on a
/// GPU and the smoke logs).
pub(crate) fn say(native: bool) {
    static NATIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if NATIVE.swap(native, std::sync::atomic::Ordering::Relaxed) != native {
        if native {
            info!("sharp pip-boy screen: the view drawn at the window's size while the Pip-Boy is up");
        } else {
            info!("sharp pip-boy screen: the chosen upscaling back");
        }
    }
}

/// The settings the world camera is drawn with: `settings` as chosen, or, while `native`, the
/// same upscaler at Native AA (render size = the window's) and no plain render scale (`None`:
/// the view is drawn at the window's size with no preparation).
pub(crate) fn settings(settings: UpscaleSettings, native: bool) -> Option<UpscaleSettings> {
    if !native {
        return Some(settings);
    }
    match settings {
        UpscaleSettings::Fsr(fsr) => Some(UpscaleSettings::Fsr(crate::fsr::FsrUpscaling { quality: UpscaleQuality::NativeAa, ..fsr })),
        UpscaleSettings::Dlss(_) => Some(UpscaleSettings::Dlss(UpscaleQuality::NativeAa)),
        UpscaleSettings::Sgsr2(_) => Some(UpscaleSettings::Sgsr2(UpscaleQuality::NativeAa)),
        // Bilinear has nothing to rebuild at Native AA: the view at the window's size, as
        // without it.
        UpscaleSettings::Bilinear(_) | UpscaleSettings::Scale(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsr::FsrUpscaling;

    fn screen(on_model: bool) -> PipBoyScreen {
        PipBoyScreen { image: Handle::default(), camera: Entity::PLACEHOLDER, on_model, pointer: None, scale: 1.0 }
    }

    fn pip(phase: Phase) -> PipBoy {
        let mut pip = PipBoy::default();
        pip.phase = phase;
        pip
    }

    #[test]
    fn only_the_full_pip_boy_on_the_arm_with_the_row_on() {
        let on = screen(true);
        for phase in [Phase::Raising, Phase::Up] {
            assert!(wanted(true, Some(&pip(phase)), Some(&on)), "{phase:?}");
            assert!(!wanted(false, Some(&pip(phase)), Some(&on)), "row off: {phase:?}");
        }
        for phase in [Phase::Down, Phase::Lowering] {
            assert!(!wanted(true, Some(&pip(phase)), Some(&on)), "{phase:?}");
        }
        // The screen menu and third person draw the image flat: not on the model.
        assert!(!wanted(true, Some(&pip(Phase::Up)), Some(&screen(false))));
        // The live glance: the game runs on behind it.
        let mut live = pip(Phase::Up);
        live.live = true;
        assert!(!wanted(true, Some(&live), Some(&on)));
        // The hidden warm-up raise.
        let mut warming = pip(Phase::Up);
        warming.warming = Some(nvf_play::pipboy::Warming {
            since: std::time::Instant::now(),
            frames: 0,
            asked_at: 0,
            covered: false,
            device: true,
            saved_frame: default(),
            saved_page: None,
            drawn: false,
        });
        assert!(!wanted(true, Some(&warming), Some(&on)));
        assert!(!wanted(true, None, Some(&on)));
        assert!(!wanted(true, Some(&pip(Phase::Up)), None));
    }

    #[test]
    fn native_keeps_the_upscaler_at_native_aa_and_drops_a_render_scale() {
        let fsr = FsrUpscaling { quality: UpscaleQuality::Performance, sharpness: 0.2, metalfx: true };
        let Some(UpscaleSettings::Fsr(native)) = settings(UpscaleSettings::Fsr(fsr), true) else { panic!("FSR stays FSR") };
        assert_eq!((native.quality, native.sharpness, native.metalfx), (UpscaleQuality::NativeAa, 0.2, true), "only the quality changes");
        assert!(matches!(settings(UpscaleSettings::Dlss(UpscaleQuality::UltraPerformance), true), Some(UpscaleSettings::Dlss(UpscaleQuality::NativeAa))));
        assert!(matches!(settings(UpscaleSettings::Sgsr2(UpscaleQuality::Balanced), true), Some(UpscaleSettings::Sgsr2(UpscaleQuality::NativeAa))));
        assert!(settings(UpscaleSettings::Scale(UVec2::new(1280, 720)), true).is_none());
    }

    #[test]
    fn off_leaves_the_choice_alone() {
        assert!(matches!(settings(UpscaleSettings::Dlss(UpscaleQuality::Performance), false), Some(UpscaleSettings::Dlss(UpscaleQuality::Performance))));
        assert!(matches!(settings(UpscaleSettings::Scale(UVec2::new(1280, 720)), false), Some(UpscaleSettings::Scale(s)) if s == UVec2::new(1280, 720)));
    }

    /// The size the view is drawn at while native: the window's own, for every temporal
    /// upscaler's Native AA (FSR's ratio and SGSR 2's policy; DLSS's DLAA asks Streamline,
    /// `dlss::sizing`, whose `mip_bias` treats render = output as DLAA).
    #[test]
    fn native_aa_draws_at_the_window_size() {
        let limits = wgpu::Limits::default();
        for output in [UVec2::new(1920, 1080), UVec2::new(2560, 1440), UVec2::new(3440, 1440)] {
            assert_eq!(UpscaleQuality::NativeAa.render_size(output), output);
            assert_eq!(super::super::sgsr2::policy(UpscaleQuality::NativeAa, output, &limits).map(|p| p.render_size), Some(output));
            assert!(UpscaleQuality::Performance.render_size(output).x < output.x, "the chosen mode draws below it");
        }
    }
}
