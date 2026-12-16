//! Sound occlusion (#6028): a placed sound with walls, floors or closed doors between it
//! and the listener is heard quieter and duller (docs/spec-notes/audio.md §14.8).
//!
//! [design] NVForever's own feature, not a claim about the original game: how, or
//! whether, the original muffles sounds behind walls is not known and is never used to
//! explain a difference from it. Off by default: the Sound tab's Sound occlusion switch
//! (`sound-occlusion`, kept in the INI) or `nvforever --sound-occlusion` turns it on.
//!
//! - **Which sounds**: every sound with a [`Pan`] whose place is known: the sound effects
//!   at a place ([`crate::sfx::SoundAt`]: effects, objects' and creatures' sources,
//!   radios in the world), the placed loops and random markers of [`crate::ambient`], and
//!   lines said at a place ([`crate::voice`], not those said through a talking activator).
//!   Sounds at the listener, interface sounds, background loops, music and 2D lines have no
//!   place and are not touched. Callers outside `SoundAt` hand their sounds in each frame
//!   with [`Occlusion::track`].
//! - **The rays** ([`blocked_share`]): from the eye of the nearer listener (the player, or
//!   split screen's second one) to [`RAYS`] points: the sound's place, and that place
//!   moved [`SPREAD`] to either side, level and across the line to it, so a sound half
//!   behind a door frame is partly muffled, not on or off. Each ray stops [`END_GAP`]
//!   short of its point, so the sound's own object (a door, the wall a shot hit, the
//!   floor under a footstep, the ceiling a fan hangs from) does not hide it. No point is
//!   moved up or down: one moved above a ceiling fan, or under a footstep, lies in the
//!   ceiling or floor, and its ray grazes that surface from far off (seen in Doc Mitchell's
//!   house, #6028). What they meet ([`sound_filter`]): walls, floors, terrain,
//!   doors and other fixed or moved-by-script objects, and glass; not actors, loose
//!   objects that physics moves, clutter, weapons, debris, trees, water, triggers or
//!   invisible walls.
//! - **How often**: a place is cast again when its last check is [`RECHECK`] old (places
//!   within [`CACHE_CELL`] of each other share a check); checks unused for [`FORGET`] are
//!   dropped.
//! - **What it does**: the share of the rays blocked, 0 to 1, is the sound's muffle
//!   ([`Pan::set_muffle`]); the sound's decoder eases to it and plays a low-pass and a
//!   loss of level by it (`crate::sfx`, [`crate::sfx::MUFFLE_EASE`]). A sound that is not
//!   muffled plays exactly as without this module. With the switch off every tracked
//!   sound's muffle goes back to 0.
//!
//! A `sound occlusion summary` line at the end of a run with the switch on.

use std::collections::HashMap;
use std::time::Instant;

use bevy::prelude::*;
use fnv_phys::layers::{self, LayerSet};
use fnv_phys::{Filter, Queries};

use crate::phys::PhysState;
use crate::player::Player;
use crate::sfx::{Pan, SecondListener, SfxSettings, SoundAt};

/// Rays cast for a place [design].
pub const RAYS: usize = 3;
/// How far the side rays' points lie from the sound's place, game units (about 0.6 m);
/// less than [`END_GAP`], so a side point pushed into the wall beside a sound is not
/// reached [design].
pub const SPREAD: f32 = 40.0;
/// How far short of its point each ray stops, game units (about 0.7 m) [design].
pub const END_GAP: f32 = 48.0;
/// How old a place's check may be before it is cast again, seconds (10 a second) [design].
pub const RECHECK: f64 = 0.1;
/// Places within this many game units share a check [design].
pub const CACHE_CELL: f32 = 16.0;
/// A check unused this long is dropped, seconds.
pub const FORGET: f64 = 1.0;

/// What occlusion rays meet [design]: no actors (their capsules, hit volumes and
/// ragdolls), no bodies physics moves (loose objects), and none of the layers a melee
/// blow passes (water, triggers, zones, invisible walls: `layers::melee_ignores`) or
/// small and thin things a sound goes round: clutter, weapons, projectiles, debris,
/// shell casings, trees, small transparent objects and bodies. Static, animated-static
/// (doors), props, terrain, ground and Transparent (glass) layers stop them.
pub fn sound_filter() -> Filter {
    let mut skip: LayerSet = layers::melee_ignores();
    for l in [
        layers::CLUTTER,
        layers::WEAPON,
        layers::PROJECTILE,
        layers::TREES,
        layers::DEBRIS_SMALL,
        layers::DEBRIS_LARGE,
        layers::SHELL_CASING,
        layers::TRANSPARENT_SMALL,
        layers::TRANSPARENT_SMALL_ANIM,
        layers::BIPED,
        layers::DEAD_BIP,
        layers::CHAR_CONTROLLER,
    ] {
        skip.insert(l);
    }
    Filter { no_actors: true, no_dynamic: true, exclude_layers: skip, ..Default::default() }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = len(v);
    (l > 1e-6 && l.is_finite()).then(|| v.map(|c| c / l))
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The points the rays to a sound at `at` heard from `eye` aim at (see the module notes):
/// the place first, then to either side of it, level and across the line from the eye.
pub fn ray_points(eye: [f32; 3], at: [f32; 3]) -> [[f32; 3]; RAYS] {
    let dir = unit(sub(at, eye)).unwrap_or([1.0, 0.0, 0.0]);
    // Across the line, level; straight up or down the line, east.
    let side = unit(cross(dir, [0.0, 0.0, 1.0])).unwrap_or([1.0, 0.0, 0.0]);
    let at_off = |k: f32| [at[0] + side[0] * k, at[1] + side[1] * k, at[2] + side[2] * k];
    [at, at_off(SPREAD), at_off(-SPREAD)]
}

/// The share of the rays from `eye` to a sound at `at` that something stops before
/// [`END_GAP`] short of their point (0 to 1), and the rays cast. A place nearer than the
/// gap, or not a number, is open (0).
pub fn blocked_share(q: &Queries<'_>, filter: &Filter, eye: [f32; 3], at: [f32; 3]) -> (f32, usize) {
    if !eye.iter().chain(at.iter()).all(|c| c.is_finite()) {
        return (0.0, 0);
    }
    let (mut blocked, mut cast) = (0, 0);
    for p in ray_points(eye, at) {
        let v = sub(p, eye);
        let reach = len(v) - END_GAP;
        if reach <= 0.0 {
            continue;
        }
        cast += 1;
        if let Some(h) = q.ray(eye, v, reach, filter) {
            blocked += 1;
            debug!("occlusion: ray to {p:?} from {eye:?} stopped at {:.0} of {reach:.0} units by {:?}", h.distance, h.owner);
        }
    }
    (blocked as f32 / RAYS as f32, cast)
}

fn cell_of(at: [f32; 3]) -> [i32; 3] {
    at.map(|c| (c / CACHE_CELL).floor() as i32)
}

#[derive(Clone, Copy, Debug)]
struct Checked {
    share: f32,
    at: f64,
    used: f64,
}

/// The sounds tracked this frame, the checks by place, and the run's counts.
#[derive(Resource, Default)]
pub struct Occlusion {
    tracked: Vec<(Entity, Pan, [f32; 3])>,
    checks: HashMap<[i32; 3], Checked>,
    /// Places checked (rays cast for a place), rays cast, checks at least half blocked,
    /// checks wholly blocked.
    pub checked: u64,
    pub rays: u64,
    pub half: u64,
    pub whole: u64,
    /// Frames that cast rays, and the time they took (seconds).
    pub frames: u64,
    pub seconds: f64,
    /// The switch was on at some time in the run.
    pub was_on: bool,
}

impl Occlusion {
    /// A sound playing at `at` with `pan` this frame (sounds that are not a
    /// [`SoundAt`]); its muffle is set after this frame's updates.
    pub fn track(&mut self, entity: Entity, pan: &Pan, at: [f32; 3]) {
        self.tracked.push((entity, pan.clone(), at));
    }

    /// The blocked share of a place, from its check when that is recent enough, else cast
    /// now.
    fn share(&mut self, q: &Queries<'_>, filter: &Filter, eye: [f32; 3], at: [f32; 3], now: f64) -> f32 {
        let key = cell_of(at);
        if let Some(c) = self.checks.get_mut(&key) {
            c.used = now;
            if now - c.at < RECHECK {
                return c.share;
            }
        }
        let (share, cast) = blocked_share(q, filter, eye, at);
        self.checked += 1;
        self.rays += cast as u64;
        self.half += u64::from(share >= 0.5);
        self.whole += u64::from(share >= 1.0);
        self.checks.insert(key, Checked { share, at: now, used: now });
        share
    }
}

/// The eye of whoever hears a sound at `at` nearest: the player's, or the second
/// listener's (split screen).
fn nearer_eye(eye: [f32; 3], second: Option<&SecondListener>, at: [f32; 3]) -> [f32; 3] {
    match SecondListener::ear(second) {
        Some(e) if len(sub(e.eye, at)) < len(sub(eye, at)) => e.eye,
        _ => eye,
    }
}

/// Sets each placed sound's muffle from the rays (see the module notes); runs after every
/// sound of the frame has been started and panned, before they are handed to the output.
#[allow(clippy::too_many_arguments)]
pub(crate) fn occlude(
    settings: Option<Res<SfxSettings>>,
    mut occ: ResMut<Occlusion>,
    phys: Option<ResMut<PhysState>>,
    player: Option<Res<Player>>,
    second: Option<Res<SecondListener>>,
    time: Res<Time<Real>>,
    sounds: Query<(Entity, &SoundAt)>,
    mut pipeline: Option<ResMut<crate::audio_decide::AudioPipeline>>,
) {
    let mut tracked = std::mem::take(&mut occ.tracked);
    let placed = sounds.iter().map(|(entity, s)| (entity, &s.pan, s.at))
        .chain(tracked.iter().map(|(entity, pan, at)| (*entity, pan, *at)));
    let mut apply = |entity, pan: &Pan, share| {
        if let Some(pipe) = pipeline.as_deref_mut() {
            pipe.update_occlusion_muffle(entity, pan, share);
        } else {
            pan.set_muffle(share);
        }
    };
    let on = settings.is_some_and(|s| s.occlusion);
    occ.was_on |= on;
    let (true, Some(mut phys), Some(player)) = (on, phys, player) else {
        for (entity, pan, _) in placed {
            apply(entity, pan, 0.0);
        }
        tracked.clear();
        occ.tracked = tracked;
        return;
    };
    let started = Instant::now();
    let rays_before = occ.rays;
    let now = time.elapsed_secs_f64();
    let filter = sound_filter();
    let eye = player.eye();
    let second = second.as_deref();
    let q = phys.world.queries_no_hitvol();
    for (entity, pan, at) in placed {
        let share = occ.share(&q, &filter, nearer_eye(eye, second, at), at, now);
        apply(entity, pan, share);
    }
    tracked.clear();
    occ.tracked = tracked;
    occ.checks.retain(|_, c| now - c.used < FORGET);
    if occ.rays > rays_before {
        occ.frames += 1;
        occ.seconds += started.elapsed().as_secs_f64();
    }
}

fn report(mut exit: MessageReader<AppExit>, occ: Res<Occlusion>) {
    if exit.read().last().is_some() && occ.was_on {
        let mean_us = if occ.frames > 0 { occ.seconds / occ.frames as f64 * 1e6 } else { 0.0 };
        info!(
            "sound occlusion summary: {} checks, {} rays, {} at least half blocked, {} wholly blocked, {} frames casting (mean {mean_us:.0} us)",
            occ.checked, occ.rays, occ.half, occ.whole, occ.frames
        );
    }
}

/// Added by [`crate::sfx::SfxPlugin`].
pub(crate) fn build(app: &mut App) {
    app.init_resource::<Occlusion>().add_systems(PostUpdate, occlude.before(crate::audio_out::AudioOutSystems)).add_systems(Last, report);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_phys::{PhysParams, PhysWorld};

    #[test]
    fn the_points_lie_at_the_place_and_level_to_its_sides() {
        // Looking east and up at a sound: the sides are north and south, at its height.
        let pts = ray_points([0.0, 0.0, 0.0], [1000.0, 0.0, 300.0]);
        assert_eq!(pts[0], [1000.0, 0.0, 300.0]);
        for p in &pts[1..] {
            assert!((p[0] - 1000.0).abs() < 1e-3 && (p[1].abs() - SPREAD).abs() < 1e-3 && (p[2] - 300.0).abs() < 1e-3, "{p:?}");
        }
        assert!(pts[1][1] * pts[2][1] < 0.0, "one to each side");
        // Straight down onto the sound: still distinct points.
        let down = ray_points([0.0, 0.0, 500.0], [0.0, 0.0, 0.0]);
        assert!(down.iter().all(|p| p.iter().all(|c| c.is_finite())));
        assert_ne!(down[1], down[2]);
    }

    /// A static slab: a floor or ceiling, x and y -1000 to 1000, z `top` - 20 to `top`.
    fn slab(w: &mut PhysWorld, id: u32, top: f32) {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        let o = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: layers::STATIC,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [1000.0, 1000.0, 10.0] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        w.add_ref(&fnv_phys::RefPose { form_id: id, position: [0.0, 0.0, top - 10.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[o]);
    }

    #[test]
    fn a_ceiling_fan_and_a_footstep_in_the_room_are_open() {
        // A room: floor at 0, ceiling from 256 up; the eye at 150 at one end.
        let mut w = PhysWorld::new(PhysParams::default());
        slab(&mut w, 1, 0.0);
        slab(&mut w, 2, 276.0);
        let filter = sound_filter();
        let q = w.queries_no_hitvol();
        let eye = [0.0, 0.0, 150.0];
        // A fan on the ceiling 750 units away (the case seen in Doc Mitchell's house).
        assert_eq!(blocked_share(&q, &filter, eye, [0.0, 750.0, 255.0]).0, 0.0);
        // A footstep on the floor.
        assert_eq!(blocked_share(&q, &filter, eye, [400.0, 300.0, 0.0]).0, 0.0);
    }

    /// A static wall across the x axis: x 490 to 510, y -400 to 400, z -300 to 500.
    fn walled() -> PhysWorld {
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        let mut w = PhysWorld::new(PhysParams::default());
        let wall = CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion: Motion::Static,
            layer: layers::STATIC,
            mass: 0.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: [10.0, 400.0, 400.0] }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        };
        w.add_ref(&fnv_phys::RefPose { form_id: 1, position: [500.0, 0.0, 100.0], rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 }, &[wall]);
        w
    }

    #[test]
    fn tracked_voice_and_ambient_preserve_live_and_start_muffle_across_ticks() {
        use crate::audio_decide::{AudioDecision, AudioPipeline, ControlSlot, SoundInfo, SoundParams, next_sound_id};
        use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
        let owner = OwnerScope::new(SessionEpoch(1), "audio", InstanceGeneration(1), TierKind::Gameplay);
        let mut app = App::new();
        let mut phys = PhysState::default();
        *phys.world = walled();
        app.insert_resource(phys)
            .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .init_resource::<Time<Real>>()
            .init_resource::<SfxSettings>()
            .init_resource::<Occlusion>()
            .init_resource::<AudioPipeline>()
            .add_systems(PostUpdate, occlude);
        let at = [1000.0, 0.0, 84.0];
        for category in ["voice", "ambient"] {
            for locked in [false, true] {
                let entity = app.world_mut().spawn_empty().id();
                let pan = Pan::center();
                let info = SoundInfo {
                    id: next_sound_id(), form: None, source: None, category: category.into(),
                    position: Some(at), path: "placed.wav".into(), looping: category == "ambient",
                    reverb_control: 0, min_distance: 0.0, max_distance: 2000.0, distance_gain: 1.0,
                };
                let params = SoundParams {
                    reverb: None, muffle: if locked { 0.75 } else { 0.0 }, muffle_scales: vec![0.5],
                    muffle_locked_by_start: locked, level_db: 0.0, lowpass_hz: None,
                    built_in: AudioDecision::default(),
                };
                let id = app.world_mut().resource_mut::<AudioPipeline>()
                    .register_started(entity, info, pan.clone(), &params, category == "voice");
                for (enabled, live) in [(true, false), (true, true), (false, true), (false, false), (true, false)] {
                    if !locked {
                        let mut pipe = app.world_mut().resource_mut::<AudioPipeline>();
                        if live && enabled {
                            assert!(pipe.set_live_control(&owner, 0, id, ControlSlot::Muffle, 0.25, 0));
                        } else if !live && !enabled {
                            assert!(pipe.clear_live_controls(&owner, id));
                        }
                    }
                    app.world_mut().resource_mut::<SfxSettings>().occlusion = enabled;
                    app.world_mut().resource_mut::<Occlusion>().track(entity, &pan, at);
                    app.update();
                    let expected = if locked { 0.75 } else if live { 0.25 } else if enabled { 0.5 } else { 0.0 };
                    assert_eq!(pan.muffle(), expected, "{category} {enabled} {locked} {live}");
                }
            }
        }
    }

    #[test]
    fn a_wall_between_blocks_every_ray_and_open_air_none() {
        let mut w = walled();
        let filter = sound_filter();
        let q = w.queries_no_hitvol();
        let (behind, cast) = blocked_share(&q, &filter, [0.0, 0.0, 100.0], [1000.0, 0.0, 84.0]);
        assert_eq!((behind, cast), (1.0, RAYS));
        let (open, _) = blocked_share(&q, &filter, [0.0, 0.0, 100.0], [-1000.0, 0.0, 84.0]);
        assert_eq!(open, 0.0);
    }

    #[test]
    fn the_sounds_own_wall_does_not_hide_it() {
        let mut w = walled();
        let filter = sound_filter();
        let q = w.queries_no_hitvol();
        // A shot's impact on the near face of the wall.
        let (share, _) = blocked_share(&q, &filter, [0.0, 0.0, 100.0], [480.0, 0.0, 84.0]);
        assert_eq!(share, 0.0);
    }

    #[test]
    fn near_or_broken_places_are_open() {
        let mut w = walled();
        let filter = sound_filter();
        let q = w.queries_no_hitvol();
        assert_eq!(blocked_share(&q, &filter, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]), (0.0, 0));
        assert_eq!(blocked_share(&q, &filter, [0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]), (0.0, 0));
    }

    #[test]
    fn a_check_is_kept_for_its_recheck_time() {
        let mut w = walled();
        let filter = sound_filter();
        let mut occ = Occlusion::default();
        let q = w.queries_no_hitvol();
        let at = [1000.0, 0.0, 84.0];
        assert_eq!(occ.share(&q, &filter, [0.0, 0.0, 100.0], at, 0.0), 1.0);
        // The listener walked round the wall: the check stands until it is old enough.
        assert_eq!(occ.share(&q, &filter, [1000.0, 500.0, 100.0], at, RECHECK / 2.0), 1.0);
        assert_eq!(occ.share(&q, &filter, [1000.0, 500.0, 100.0], at, RECHECK * 1.5), 0.0);
        assert_eq!((occ.checked, occ.rays, occ.half, occ.whole), (2, 2 * RAYS as u64, 1, 1));
    }
}
