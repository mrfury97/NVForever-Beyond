//! The lamp slots of a view (rt_shadows.rs, docs/design/rt-shadows.md "Lamp slots") [design]:
//! which of the room's lamps get a shadow ray, chosen in the main world each frame. Pure but for
//! [`slots`], the system that feeds it.

use crate::rtgi_collect::capture::{CaptureLimits, Lighting};
use bevy::camera::primitives::{Frustum, Sphere};
use bevy::math::Vec3A;
use bevy::prelude::*;

/// Slots a view: four, one RGBA8 texel of visibility in S1b [design, plan §4; K per preset is
/// still the user's to choose].
pub(crate) const K: usize = 4;
/// A lamp in a slot keeps it against a candidate not this many times better (ALC's rule,
/// light_shadows.rs `KEEP`).
pub(crate) const KEEP: f32 = crate::light_shadows::KEEP;

/// The slots of a view: a lamp in each, or none.
pub(crate) type Slots<T> = [Option<T>; K];

/// An estimate of a lamp's light on the screen [design]: its brightness (the display colour's
/// luminance) times its reach over its distance from the eye, a quarter of its reach added below
/// so that a lamp at the eye is not without bound. No light, no reach or a value that is no
/// number: 0, never chosen.
pub(crate) fn score(display: [f32; 3], range: f32, distance: f32) -> f32 {
    let lum = 0.2126 * display[0] + 0.7152 * display[1] + 0.0722 * display[2];
    let s = lum * range / (distance.max(0.0) + 0.25 * range);
    if lum > 0.0 && range > 0.0 && s.is_finite() {
        s
    } else {
        0.0
    }
}

/// The slots of this frame, from the candidates (each lamp once, with its [`score`]; only those
/// whose light reaches the view) and the last frame's. A lamp keeps its slot, by index, while it is
/// a candidate; a slot frees when its lamp is not. Free slots take the best candidates without one,
/// lowest index first; then, while the best of those is more than [`KEEP`] times the weakest
/// holder, it takes that holder's slot. Ties go to the lower id, so the answer is the same each
/// time for the same input.
pub(crate) fn choose<T: Copy + Ord>(candidates: &[(T, f32)], previous: &Slots<T>) -> Slots<T> {
    let mut ranked: Vec<(T, f32)> = candidates.iter().copied().filter(|c| c.1 > 0.0).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let score_of = |id: T| ranked.iter().find(|c| c.0 == id).map(|c| c.1);
    let mut out: Slots<T> = previous.map(|s| s.filter(|id| score_of(*id).is_some()));
    for (id, s) in ranked.iter().copied() {
        if out.contains(&Some(id)) {
            continue;
        }
        if let Some(free) = out.iter_mut().find(|slot| slot.is_none()) {
            *free = Some(id);
            continue;
        }
        let weakest = (0..K).filter_map(|i| out[i].and_then(score_of).map(|w| (i, w))).min_by(|a, b| a.1.total_cmp(&b.1));
        match weakest {
            Some((i, w)) if s > KEEP * w => out[i] = Some(id),
            // The candidates come best first: none after this one is clearly better either.
            _ => break,
        }
    }
    out
}

/// A lamp's ids resolved to bevy_pbr's clustered-light index of this frame (`entity_to_index`),
/// [`NONE`] where a slot is empty or its lamp is not among this frame's clustered lights (culled,
/// hidden, over the cap): such a slot is unshadowed, never another lamp's.
pub(crate) fn resolve<T: Copy>(slots: &Slots<T>, index: impl Fn(T) -> Option<usize>) -> [u32; K] {
    slots.map(|s| s.and_then(&index).and_then(|i| u32::try_from(i).ok()).filter(|i| *i != NONE).unwrap_or(NONE))
}

/// No lamp in the slot.
pub(crate) const NONE: u32 = u32::MAX;

/// Main world: a view's slots ([`choose`]), on the world camera.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RtSlots(pub(crate) Slots<Entity>);

/// PostUpdate, after the transforms and frusta: the world camera's slots from the interior's
/// lamps as the bounce light sees them. Outdoors, or where the light is not read, the slots are
/// empty (nothing to trace).
pub(crate) fn slots(
    mut commands: Commands,
    streamer: Option<Res<crate::world::Streamer>>,
    lighting: Lighting,
    mut cams: Query<(Entity, &GlobalTransform, &Frustum, Option<&mut RtSlots>), crate::fly::WorldCamera>,
) {
    let Ok((cam, at, frustum, held)) = cams.single_mut() else { return };
    let root = streamer.as_deref().and_then(|s| s.loaded.get(&crate::rtgi_volume::entry::INTERIOR)).copied();
    let previous = held.as_deref().map_or([None; K], |h| h.0);
    let next = match root.map(|r| lighting.seen(r, CaptureLimits::default().lamps)) {
        Some(Ok(seen)) => {
            let eye = at.translation();
            let candidates: Vec<(Entity, f32)> = seen
                .lamps
                .iter()
                .filter(|l| frustum.intersects_sphere(&Sphere { center: Vec3A::from_array(l.lamp.position), radius: l.lamp.range }, true))
                .map(|l| (l.entity, score(l.lamp.display, l.lamp.range, eye.distance(Vec3::from_array(l.lamp.position)))))
                .collect();
            choose(&candidates, &previous)
        }
        _ => [None; K],
    };
    match held {
        Some(mut h) if h.0 != next => h.0 = next,
        Some(_) => {}
        None => {
            commands.entity(cam).insert(RtSlots(next));
        }
    }
}
