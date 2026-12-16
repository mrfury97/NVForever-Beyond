//! The exterior bounce light's window (#3009, fork-notes contract "Exterior bounce light, first
//! version", docs/design/rtgi-volume.md "The exterior window: driver") [design], an engineering
//! choice, not the original game's: one probe grid that follows the camera outdoors, solved on the
//! GPU a frame's points at a time into the volume the shader reads. **Off unless asked for**: the
//! Ray-traced bounce light row with its Bounce light outdoors row (rt_settings.rs, off in every
//! preset; not under Physical lighting, [`wanted_of`]) or, in builds with the aids (`crate::dev_aids`), the developer aid
//! `NVF_PLAY_DEBUG_RTGI_WINDOW=1`, which wins where it is set, add it; without them nothing here
//! exists: no resource, system, thread, request or texture.
//!
//! The parts: [`collect`], the window's scene (slice S1); [`schedule`], the window's arithmetic
//! (where it stands, when it moves, what a moved one keeps, the order of the points); the driver
//! (slice S4): the main world's visit, request, scene and window ([`driver`]), the work off the
//! frame ([`jobs`]), what the worlds share ([`link`]) and the render world's solving ([`render`]).
//! The kernel's window mode is nvf-rtgi-live's (`Config::window`, slice S2), the read the shader's
//! (rtgi_volume.wesl, slice S3).
//!
//! The kernel bounces the sun (rtgi-volume.md "The exterior window: the sun"): the scene's light is
//! the lamps of the window's cells with the exterior's ambient and directionals. The main world
//! samples fixtures twice a second and the sky each frame ([`driver`]), and the render world puts
//! the combined light into the kernel between frames ([`render`]).
//!
//! The aids: `NVF_PLAY_DEBUG_RTGI_WINDOW=1` on; `NVF_PLAY_DEBUG_RTGI_WINDOW_POINTS` the points solved
//! a frame (default 512); `NVF_PLAY_DEBUG_RTGI_WINDOW_RAYS` the rays a point (default 256); and the
//! window's read's own, `NVF_PLAY_DEBUG_RTGI_SKY_STRENGTH`, `NVF_PLAY_DEBUG_RTGI_SKY_VIEW` and
//! `NVF_PLAY_DEBUG_RTGI_SUN_GAIN` (the gain on the bounce, 0..4, default 1).

use bevy::prelude::*;
use collect::WindowShape;

pub(crate) mod collect;
mod driver;
mod jobs;
mod link;
mod render;
mod schedule;

const AID: &str = "NVF_PLAY_DEBUG_RTGI_WINDOW";
const POINTS_AID: &str = "NVF_PLAY_DEBUG_RTGI_WINDOW_POINTS";
const RAYS_AID: &str = "NVF_PLAY_DEBUG_RTGI_WINDOW_RAYS";
/// [design, contract] Points solved a frame, and rays a point.
const POINTS: u32 = 512;
const RAYS: usize = 256;
/// The made volume's aid, which asks for a volume of its own.
const MADE_AID: &str = "NVF_PLAY_DEBUG_RTGI_MADE";

/// What the aids asked for, in both worlds.
#[derive(Resource, Clone, Copy, Debug)]
pub(crate) struct Aids {
    pub shape: WindowShape,
    pub points: u32,
    pub rays: usize,
    pub emission_gain: f32,
}

/// The aid where it is set, else the bounce light's rows: on and outdoors (rt_settings.rs), and
/// not under Physical lighting ([`wanted_of`]).
pub(crate) fn wanted() -> bool {
    let c = crate::rt_settings::choice();
    wanted_of(crate::dev_aids::var(AID), c.bounce, c.outdoors, nvf_assets::authored::physical_pbr())
}

/// [`wanted`] for the aid's value `aid` (`None`: not set), the rows `bounce` and `outdoors`, and
/// Physical lighting `physical`. Without the aid the window is not made under Physical lighting
/// [design]: the physical hook gives the cube's light exactly wherever the exterior window is bound
/// (rtgi_volume.wesl `nvf_rtgi_physical`, `sky.x`), so the window would cost its kernel, readbacks
/// and draws on the shared budget for an identical picture; the shared rule greys the row there
/// (nvf_settings_layout `NEEDS_CHOICE`). The aid set to `1` still makes it, for development under
/// Physical lighting.
pub(crate) fn wanted_of(aid: Option<String>, bounce: bool, outdoors: bool, physical: bool) -> bool {
    crate::rt_settings::aid_or(aid, "1", bounce && outdoors && !physical)
}

/// A whole number of the aid `name` within `range`, else `default` (said once).
fn whole(name: &str, default: usize, range: std::ops::RangeInclusive<usize>) -> usize {
    let Some(text) = crate::dev_aids::var(name) else { return default };
    match text.trim().parse::<usize>().ok().filter(|n| range.contains(n)) {
        Some(n) => n,
        None => {
            warn!("{name}={text:?} is no whole number within {range:?}; using {default}");
            default
        }
    }
}

/// The window's driver where it is [`wanted`] (in play only: it takes the loaded cells); nothing at
/// all otherwise. Not beside the made volume's aid, which asks for its own volume.
pub(crate) fn add(app: &mut App) {
    if !wanted() {
        let c = crate::rt_settings::choice();
        if crate::dev_aids::var(AID).is_none() && c.bounce && c.outdoors && nvf_assets::authored::physical_pbr() {
            info!("rtgi window: not under Physical lighting yet (its light loop keeps the sky's own light outdoors); the stock light outdoors");
        }
        return;
    }
    if crate::dev_aids::var(MADE_AID).is_some() {
        return warn!("rtgi window: not with {MADE_AID}, which asks for a volume of its own; the stock light outdoors");
    }
    let aids = Aids {
        shape: WindowShape::default(),
        points: whole(POINTS_AID, POINTS as usize, 1..=65_536) as u32,
        emission_gain: crate::dev_aids::rtgi_emission_gain(),
        rays: whole(RAYS_AID, RAYS, 1..=nvf_rtgi::MOST_RAYS),
    };
    let by = if crate::dev_aids::var(AID).is_some() { format!("{AID}=1") } else { "the Bounce light outdoors row".to_string() };
    info!(
        "rtgi window: on ({by}): {:?} points {} apart around the camera, {} points a frame, {} rays a point, sky strength {:.2}, sun gain {:.2}",
        aids.shape.points,
        aids.shape.spacing,
        aids.points,
        aids.rays,
        crate::rtgi_volume::sky_strength(),
        crate::rtgi_volume::sun_gain()
    );
    let link = link::Link::default();
    app.insert_resource(driver::Driver::new(link.clone(), aids)).add_systems(Last, driver::drive.after(nvf_play::loading::LoadingFinish));
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render::add(render_app, link, aids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows make the window outdoors with the bounce light, not under Physical lighting; the
    /// aid decides wherever it is set, in either lighting.
    #[test]
    fn the_window_is_not_made_under_physical_lighting_unless_the_aid_asks() {
        assert!(wanted_of(None, true, true, false), "the rows, display lighting");
        assert!(!wanted_of(None, true, true, true), "the rows under Physical lighting: nothing to show");
        assert!(!wanted_of(None, true, false, false) && !wanted_of(None, false, true, false), "a row off");
        for physical in [false, true] {
            assert!(wanted_of(Some("1".into()), false, false, physical), "the aid on (physical {physical})");
            assert!(!wanted_of(Some("0".into()), true, true, physical), "the aid off (physical {physical})");
        }
    }
}
