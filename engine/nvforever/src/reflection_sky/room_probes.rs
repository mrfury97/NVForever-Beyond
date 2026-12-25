//! Room probes: a reflection cube for each room of an interior near the eye (#6108) [design].
//! NVForever's own rendering, as the rest of the reflection cube (module notes of
//! reflection_sky.rs); nothing here describes the original.
//!
//! The world camera's cube holds the analytic room around the eye: the box of the room
//! marker the eye is in and the lamps reaching it. Alone, it was what every authored surface
//! in view reflected, whichever room the surface stood in. Looking from a small lit room
//! through a portal into a larger, dimmer one, the far room's metal reflected the near
//! room's lit walls; one step through the portal and the camera's cube became the far
//! room's own, and the same floor and pillars went dark [observed 2026-12-11: Hidden Valley's
//! bunker, the corridor 000E3498 and McNamara's command room 000E3499, with an authored set
//! on the war room's textures; issue #6108, a player report].
//!
//! - **Which rooms**: the [`MAX_ROOM_PROBES`] room boxes of the interior's markers nearest
//!   the eye (0 for a box holding it, ties by reference), within [`LAMP_DISTANCE`]
//!   ([`probe_rooms`]). By distance, not by view, so turning around neither makes nor drops
//!   a probe; the rooms the eye is in are among them, so stepping through a portal keeps
//!   both rooms' probes.
//! - **What each holds**: the analytic room of its own box, lit by the lamps reaching that
//!   box, seen from the eye moved into the box ([`clamp_into`]): from inside, the eye itself
//!   (the camera's own cube has the same content), from outside the nearest point of the
//!   box, so a room's content does not jump when the eye crosses into it.
//! - **How**: each is a Bevy light probe (`LightProbe`, a reflection probe: its transform
//!   scales the unit cube to the box) with a [`ReflectionCube`] of its own;
//!   environment_light.rs puts its `EnvironmentMapLight` on once its first fill is on the GPU. A
//!   fragment inside a probe's box reads that probe's cube, any other the camera's
//!   (bevy_pbr `environment_map_light`); Bevy takes the 8 probes nearest the camera
//!   (`MAX_VIEW_LIGHT_PROBES`). Only authored materials read either: the reflection gate
//!   (lights.rs, pbr_functions.wesl `NVF_LIGHTS_DISPLAY`) still applies, and a view without a cube of its own keeps
//!   its authored metals at metallic 0 (nif_material.wesl `nvf_view_has_cube`).
//! - **When**: checked with the camera's cube ([`CHECK_INTERVAL`]), each refilled on the
//!   worker as the camera's is (a [`FillQueue`] of its own) when its inputs moved past a step
//!   ([`Inputs::change`]); a refill fades in ([`fades`]).
//! - **Not under Physical lighting**: there the camera's cube is paired with the sky's
//!   diffuse cube (environment_light.rs), and a probe's black diffuse cube would take that
//!   diffuse light from authored surfaces in its box. One cube, as before, there.
//! - **Under Scene** (the scene cube installed, scene_cube.rs): while a capture is bound, the
//!   room marker it is anchored to gets no probe (reflection_sky.rs `wanted_probes`), so the
//!   world camera's cube, that capture, serves it; the other near rooms keep theirs, the
//!   eye's own too until its capture is the one shown.
//! - **Logged**: `reflection sky: room probes in <cell>: <n> rooms (<ids>)` when the set
//!   changes (under Scene with `; the room <id> of the shown capture has none, the captured scene serves it`), each probe's first fill and its first with lamps (`reflection sky: room probe <id> in <cell>: …`, with
//!   the lamps it took and those in reach it left out past the [`MAX_LAMPS`] nearest), and in
//!   the summary the probe fills and the most probes at once.

use super::*;
use bevy::camera::visibility::RenderLayers;
use bevy::light::LightProbe;
use crate::place_layers::{Slot, SlotAware};

/// The most room probes at once: Bevy's reflection probes per view (bevy_pbr light_probe
/// `MAX_VIEW_LIGHT_PROBES`) [documented: engine/vendor/bevy_pbr/src/light_probe/mod.rs].
pub const MAX_ROOM_PROBES: usize = 8;

/// A room's probe (module notes).
#[derive(Component)]
pub struct RoomProbe {
    /// The room marker's reference.
    pub room: u32,
    /// The inputs of the newest fill asked.
    last: Option<Inputs>,
    /// Lamps in reach of the box at the newest ask, taken or not (the log line).
    in_reach: usize,
    queue: FillQueue<FillRequest, Task<Filled>>,
    /// Whether a fill was logged, and whether that one had lamps (the first fill with lamps
    /// is logged too, as the lights may come after the probe).
    logged: Option<bool>,
}

impl RoomProbe {
    pub(crate) fn new(room: u32) -> RoomProbe {
        RoomProbe { room, last: None, in_reach: 0, queue: FillQueue::default(), logged: None }
    }
}

/// The point of `room` nearest `p` (Bevy space): `p` itself inside.
pub fn clamp_into(room: &RoomBox, p: Vec3) -> Vec3 {
    let l = room.axes.transpose() * (p - room.centre);
    room.centre + room.axes * l.clamp(-room.half, room.half)
}

/// The rooms that get a probe (module notes, "Which rooms"): indices into `rooms`, the
/// nearest first. `eye` in game space.
pub fn probe_rooms(rooms: &[crate::rooms::RoomBox], eye: Vec3) -> Vec<usize> {
    let mut near: Vec<(f32, u32, usize)> = rooms
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let l = r.rot.transpose() * (eye - r.center);
            ((l.abs() - r.half).max(Vec3::ZERO).length(), r.id, i)
        })
        .filter(|(d, ..)| *d <= LAMP_DISTANCE)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.truncate(MAX_ROOM_PROBES);
    near.into_iter().map(|(.., i)| i).collect()
}

/// The probe's transform (Bevy space): the light probe's unit cube scaled to the box.
pub fn probe_transform(room: &RoomBox) -> Transform {
    Transform { translation: room.centre, rotation: Quat::from_mat3(&room.axes), scale: room.size() }
}

/// What a room's cube is made from: the interior's light (as the camera's cube takes it,
/// [`gather`]) and the analytic room of the room's own box seen from the eye moved into it.
/// Also the count of lamps in reach of the box (taken or left out).
pub fn probe_inputs(light: &InteriorLight, id: u32, room: RoomBox, eye: Vec3, lamps: &[(u64, Lamp)]) -> (Inputs, usize) {
    let at = clamp_into(&room, eye);
    let t0 = crate::lamp_probe::on().then(std::time::Instant::now);
    let reach = lamps.iter().filter(|(_, l)| l.colour.max_element() > COLOUR_STEP && l.radius > 0.0 && l.position.distance(at) <= LAMP_DISTANCE && l.reaches(&room)).count();
    let t1 = t0.map(|t| (t, std::time::Instant::now()));
    let inputs = Inputs::Indoors {
        cell: light.cell,
        ambient: light.ambient,
        fog: light.fog,
        room: room_inputs(at, BoxSource::Marker(id), room, lamps, light.sun, light.sun_dir, light.fog_range),
    };
    if let Some((t0, t1)) = t1 {
        use crate::lamp_probe::{add, K};
        add(K::ProbePasses, 1);
        add(K::ProbeLamps, lamps.len() as u64);
        add(K::ProbeReachNs, (t1 - t0).as_nanos() as u64);
        add(K::ProbeInputsNs, t1.elapsed().as_nanos() as u64);
    }
    (inputs, reach)
}

/// Make, refill and drop the probes for this check (module notes): `wanted` are the rooms'
/// (reference, box), nearest first; none outdoors, under Physical lighting or without rooms.
/// `served`: the room of the bound capture, left to the captured scene (reflection_sky.rs
/// `wanted_probes`), named in the set's log line.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    state: &mut ReflectionSky,
    commands: &mut Commands,
    probes: &mut Query<(Entity, &mut RoomProbe)>,
    light: Option<&InteriorLight>,
    wanted: &[(u32, RoomBox)],
    served: Option<u32>,
    eye: Vec3,
    lamps: &[(u64, Lamp)],
    profile: &DomeProfile,
    slot: Slot,
) {
    let mut have: Vec<u32> = Vec::new();
    for (entity, mut probe) in probes.iter_mut() {
        let Some((_, room)) = wanted.iter().find(|(id, _)| *id == probe.room) else {
            commands.entity(entity).despawn();
            continue;
        };
        have.push(probe.room);
        let Some(light) = light else { continue };
        let (inputs, reach) = probe_inputs(light, probe.room, *room, eye, lamps);
        let reason = match &probe.last {
            Some(last) => match inputs.change(last) {
                Some(r) => Some(r),
                None => {
                    // The reach just counted is thrown away (#7558).
                    crate::lamp_probe::add(crate::lamp_probe::K::ProbeDiscarded, 1);
                    continue;
                }
            },
            None => None,
        };
        probe.in_reach = reach;
        crate::lamp_probe::add(crate::lamp_probe::K::ProbeRefills, 1);
        ask(state, &mut probe, entity, inputs, reason, profile);
    }
    let cell = light.and_then(|l| l.cell);
    for (id, room) in wanted {
        if have.contains(id) {
            continue;
        }
        let Some(light) = light else { continue };
        // On the current seamless doors place's slot (place_layers.rs): `SlotAware` lets
        // `follow` remap it on crossings, and starting on `slot.place()` for B/C matches
        // `follow` on the spawn frame itself.
        let entity = commands.spawn((LightProbe::default(), probe_transform(room), Visibility::default(), SlotAware)).id();
        if slot != Slot::A {
            commands.entity(entity).insert(RenderLayers::layer(slot.place()));
        }
        let mut probe = RoomProbe::new(*id);
        let (inputs, reach) = probe_inputs(light, *id, *room, eye, lamps);
        probe.in_reach = reach;
        ask(state, &mut probe, entity, inputs, None, profile);
        commands.entity(entity).insert(probe);
    }
    let ids: Vec<u32> = wanted.iter().map(|(id, _)| *id).collect();
    state.probes_most = state.probes_most.max(ids.len());
    if state.probe_set_logged.as_ref() != Some(&(cell, ids.clone(), served)) {
        if !ids.is_empty() || served.is_some() {
            let names: Vec<String> = ids.iter().map(|id| format!("{id:08X}")).collect();
            let scene = served.map_or(String::new(), |id| format!("; the room {id:08X} of the shown capture has none, the captured scene serves it"));
            info!("reflection sky: room probes in {}: {} rooms ({}){scene}", cell.map_or("?".to_string(), |c| format!("{c:08X}")), ids.len(), names.join(", "));
        }
        state.probe_set_logged = Some((cell, ids, served));
    }
}

fn ask(state: &mut ReflectionSky, probe: &mut RoomProbe, entity: Entity, inputs: Inputs, reason: Option<Refill>, profile: &DomeProfile) {
    let request = FillRequest { inputs: inputs.clone(), profile: profile.clone(), reason, gather_ms: 0.0, target: (entity, None), means: false };
    let hold = state.hold.clone();
    probe.queue.ask(request, |r| spawn_fill(r, hold));
    probe.last = Some(inputs);
}

/// Each frame: move the probes' finished fills into their cubes (a new cube on the first),
/// fading a refill in as the camera's cube does.
pub fn apply(
    mut commands: Commands,
    mut state: ResMut<ReflectionSky>,
    mut images: ResMut<Assets<Image>>,
    mut probes: Query<(Entity, &mut RoomProbe, Option<&mut ReflectionCube>)>,
) {
    let hold = state.hold.clone();
    for (entity, mut probe, cube) in &mut probes {
        let Polled::Done(request, filled) = probe.queue.poll(check_ready, |r| spawn_fill(r, hold.clone())) else { continue };
        match cube {
            Some(mut cube) if fades(request.reason) => cube.fade_to(filled.levels, FADE_SECONDS),
            Some(mut cube) => cube.set_levels(filled.levels),
            None => {
                let mut cube = ReflectionCube::new(&mut images);
                cube.set_levels(filled.levels);
                commands.entity(entity).insert(cube);
            }
        }
        state.probe_fills += 1;
        state.slowest_ms = state.slowest_ms.max(filled.ms);
        let Inputs::Indoors { cell, room: Some(r), .. } = &request.inputs else { continue };
        if probe.logged.is_none() || (probe.logged == Some(false) && !r.lamps.is_empty()) {
            probe.logged = Some(!r.lamps.is_empty());
            let size = r.room.size();
            info!(
                "reflection sky: room probe {:08X} in {}: box {:.0} x {:.0} x {:.0} game units (x y height), {} lamps, {} in reach left out past the {MAX_LAMPS} nearest, filled in {:.2} ms on a worker",
                probe.room,
                cell.map_or("?".to_string(), |c| format!("{c:08X}")),
                size.x,
                size.y,
                size.z,
                r.lamps.len(),
                probe.in_reach.saturating_sub(r.lamps.len()),
                filled.ms
            );
        }
    }
}
