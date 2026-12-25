//! Seamless doors: the swap (#5771, docs/design/seamless-doors.md).
//!
//! [`apply_swap`] applies a [`PlaceSwap`] on the play side, an exclusive system at the end of
//! `PlaySet::Physics`, in this order:
//! 1. physics: the current and staged worlds trade places and the player's character goes
//!    with the player, put down at the door's XTEL by door travel's arrival rule
//!    (`PhysState::swap_place`); furniture holding the player lets go, as on travel;
//! 2. the player: feet, `placed` and heading (the pitch kept); the camera, the body's eye and
//!    view and the crosshair's line move with the player, so this frame is drawn from the
//!    place entered;
//! 3. `Location` is the place entered;
//! 4. the simulation's player stands there, in the cell entered; the game completes the
//!    door's deferred activation (`Game::complete_door_crossing`: the door's arrival, the cell
//!    entered, the teammates and followers brought along, and pursuing fighters noted) unless
//!    it did already (a door a
//!    script activated, `Crossing::completed`), and the script runtime takes the cell as
//!    entered (`Runtime::crossed_into`), so it is not entered twice; a conversation whose
//!    speaker stays in the place left ends ([`speaker_left_behind`]), as nobody there can be
//!    talked to [owner 2026-12-06, #5771: the view zoomed 52,000 units to a speaker left in
//!    the other place];
//! 5. [`SwapCount`] counts the crossing: a camera cut for every temporal history;
//! 6. the place left is the staged place now, through the door arrived at back to the door
//!    used ([`DoorLink::reversed`](super::DoorLink::reversed)), loaded already and ready
//!    ([`StageEvent::Restaged`]): E on that door cuts straight back.
//!
//! nvforever's readers of the same `PlaceSwap` swap the render side that frame. No `Travel`
//! is sent, no loading screen shows, nothing is reset or despawned. The autosave after it is
//! `crate::save`'s.
//!
//! Every rule here is NVForever's own [design, #5771].

use super::{Phase, PlaceSwap, StageEvent, Staged, StagedPlace, SwapCount};
use crate::activate::outcome::heading_deg;
use crate::control::{Crosshair, PlayerControl};
use crate::furniture::PlayerSeat;
use crate::phys::{PhysState, StagedPhys, SwapArrival};
use crate::player::{sim_pitch, Player};
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::space::{to_bevy, to_game};
use crate::{Location, PlaySet, PlayerCamera};
use bevy::ecs::message::MessageCursor;
use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use fnv_sim::FormId;
use fnv_world::doorway::PairTransform;

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, apply_swap.in_set(PlaySet::Physics).after(crate::control::place_camera).after(super::stage::stage).after(super::fade::run));
}

/// What [`apply_swap`] changes.
type Swapping = (
    MessageWriter<'static, StageEvent>,
    Res<'static, Time<Real>>,
    ResMut<'static, Staged>,
    ResMut<'static, SwapCount>,
    ResMut<'static, PhysState>,
    Option<ResMut<'static, StagedPhys>>,
    (ResMut<'static, Player>, ResMut<'static, PlayerControl>, ResMut<'static, PlayerSeat>, ResMut<'static, Location>),
    (ResMut<'static, SimState>, Option<ResMut<'static, ScriptState>>),
    Query<'static, 'static, &'static mut Transform, With<PlayerCamera>>,
);

/// The play side of a crossing (module notes).
pub fn apply_swap(world: &mut World, mut seen: Local<MessageCursor<PlaceSwap>>, state: &mut SystemState<Swapping>) {
    let Some(swap) = world.get_resource::<Messages<PlaceSwap>>().and_then(|m| seen.read(m).last().copied()) else { return };
    let Ok((mut events, time, mut staged, mut count, mut phys, mut staged_phys, (mut player, mut control, mut seat, mut location), (mut sim, mut script), mut cams)) = state.get_mut(world) else {
        warn!("seamless: the crossing of door 0x{:08X} was not applied: the play resources are missing", swap.door);
        return;
    };
    let mut send = |e| {
        events.write(e);
    };
    let Some(link) = staged.place.as_ref().map(|s| s.link).filter(|l| l.door == swap.door) else {
        warn!("seamless: a crossing of door 0x{:08X}, which is not the staged door; nothing moved", swap.door);
        return;
    };
    let Some(other) = staged_phys.as_mut().and_then(|p| p.0.as_deref_mut()) else {
        warn!("seamless: no staged physics for {:?}; the crossing of door 0x{:08X} is dropped", swap.to, swap.door);
        staged.release("no staged physics to cross into", &mut send);
        return;
    };
    // 1. Physics.
    if seat.hold.is_some() || seat.on.is_some() {
        info!("seamless: the player was held by furniture ({:08X}); it lets go", seat.on.unwrap_or(0));
        seat.travelled();
    }
    let feet = phys.swap_place(other, SwapArrival { feet: swap.feet, heading_deg: swap.heading_deg });
    // 2. The player, and what follows the player's move.
    let heading = swap.heading_deg.to_radians();
    let cut = PairTransform { from: player.feet, to: feet, yaw: player.heading - heading };
    let pitch = player.pitch;
    (player.feet, player.placed, player.heading) = (feet, Some(feet), heading);
    player.body_eye = player.body_eye.map(|e| cut.point(e));
    player.body_view = player.body_view.map(|q| Quat::from_rotation_z(cut.yaw) * q);
    control.crosshair = control.crosshair.map(|c| carried(&cut, c));
    for mut t in &mut cams {
        carry_camera(&cut, &mut t);
    }
    // 3. The place.
    *location = swap.to;
    // 4. The simulation's player, then the door's activation completed.
    let from = sim.world.peek(FormId::PLAYER_REF).map(|p| (p.cell, p.pos));
    match sim.world.get(FormId::PLAYER_REF) {
        Ok(s) => {
            (s.pos, s.cell) = (feet, Some(FormId(swap.cell)));
            (s.rot[2], s.rot[0]) = (heading, sim_pitch(pitch));
        }
        Err(e) => warn!("seamless: the simulation's player reference: {e}"),
    }
    let completed = staged.crossing.is_some_and(|c| c.completed);
    if let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) {
        with_world(rt, &mut sim, |rt| {
            if !completed {
                rt.game.complete_door_crossing(FormId(swap.door), Some(FormId(swap.cell)), from);
            }
            rt.crossed_into(FormId(swap.cell));
            if let Some(speaker) = rt.game.dialogue.as_ref().map(|c| c.through.unwrap_or(c.actor)).filter(|&s| speaker_left_behind(&rt.game.world, s, swap.to)) {
                info!("seamless: the conversation with {} ends: its speaker stays in the place left", rt.game.data.name(speaker));
                rt.game.end_dialogue();
            }
        });
    }
    // 5. The camera cut.
    count.0 += 1;
    let now = time.elapsed_secs();
    let (frames, secs) = staged.crossing.map_or((0, 0.0), |c| (c.frames, now - c.began));
    info!("seamless: crossed 0x{:08X} into {:?} ({:?}, {frames} frames and {secs:.2} s from E)", swap.door, swap.to, swap.mode);
    // 6. The place left, staged behind the door arrived at. Its XTEL lands in front of the
    // door used, in the cell `teleport_cell` gives it (a mutual link has it).
    let back = sim.refs.get(FormId(link.partner)).and_then(|q| q.teleport).and_then(|tq| Some((sim.refs.teleport_cell(&tq)?.0, (tq.pos, heading_deg(tq.rot)))));
    let Some((cell, arrival)) = back else {
        // The place left goes; a held crossing's black still clears (`fade::run`).
        staged.drop_place("the door arrived at leads nowhere back", &mut send);
        return;
    };
    let back = link.reversed(swap.from, cell, arrival);
    staged.place = Some(StagedPlace { link: back, phase: Phase::Ready, since: now, away_since: None });
    send(StageEvent::Restaged(back));
}

/// Whether `speaker` (a conversation's actor, or the activator it talks through) stands in
/// another place than `to`, the place entered ([`stands_in`]). One with no cell (made
/// nowhere) is not left behind.
pub fn speaker_left_behind(world: &fnv_sim::World, speaker: FormId, to: crate::Location) -> bool {
    stands_in(world, speaker, to) == Some(false)
}

/// Whether `actor` stands in `place`, by its cell as the simulation has it (its placed one
/// when it was never moved): not when in another interior, outdoors while `place` is an
/// interior, or in an interior or another worldspace while `place` is outdoors. `None` for
/// one with no cell (made nowhere).
pub fn stands_in(world: &fnv_sim::World, actor: FormId, place: crate::Location) -> Option<bool> {
    let cell = world.peek(actor).and_then(|s| s.cell).or_else(|| world.placed.get(actor).and_then(|p| p.cell))?;
    Some(match place.interior {
        Some(c) => cell.0 == c,
        None => world.placed.world_of(cell).is_some_and(|w| w.0 == place.world),
    })
}

/// The crosshair's line moved by `cut` (game space).
fn carried(cut: &PairTransform, c: Crosshair) -> Crosshair {
    Crosshair { camera: cut.point(c.camera), dir: cut.dir(c.dir), pivot: cut.point(c.pivot), shoulder: c.shoulder }
}

/// The camera's pose (Bevy space) moved by `cut` (game space; a turn about game +Z is one
/// about Bevy +Y).
fn carry_camera(cut: &PairTransform, t: &mut Transform) {
    t.translation = to_bevy(cut.point(to_game(t.translation)));
    t.rotation = Quat::from_rotation_y(cut.yaw) * t.rotation;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::{look_dir, look_rotation};
    use bevy::ecs::message::Messages;
    use fnv_sim::refs::{PlacedRef, Teleport};

    const OUTSIDE: Location = Location { world: 0xA, interior: None };
    const SALOON: Location = Location { world: 0xA, interior: Some(0x11) };
    /// The exterior cell the saloon's outside door stands in.
    const STREET: u32 = 0xE1;
    /// Where the player stands outside, facing 40° and looking down a little.
    const FEET: [f32; 3] = [90.0, 230.0, 10.0];
    const EYE: [f32; 3] = [90.0, 230.0, 130.0];
    /// The inside door's XTEL: where crossing back lands, in front of the outside door.
    const BACK: [f32; 3] = [140.0, 230.0, 0.0];

    /// The saloon's outside door 0x10, its partner inside 0x20 (in the saloon's cell 0x11).
    fn saloon() -> super::super::DoorLink {
        super::super::DoorLink { partner: 0x20, ..super::super::tests::link(0x10, SALOON) }
    }

    /// The two doors placed, each leading to the other.
    fn doors(link: &super::super::DoorLink) -> [PlacedRef; 2] {
        let door = |id: u32, cell: u32, to: u32, pos: [f32; 3], heading: f32| PlacedRef {
            cell: Some(FormId(cell)),
            stored_in: Some(FormId(cell)),
            teleport: Some(Teleport { door: FormId(to), pos, rot: [0.0, 0.0, heading.to_radians()], no_alarm: false }),
            ..crate::sim::placed_ref(id)
        };
        [door(link.door, STREET, link.partner, link.arrival.0, link.arrival.1), door(link.partner, link.cell, link.door, BACK, 200.0)]
    }

    /// The play side before a crossing: the player outside at `FEET` facing 40°, the camera
    /// at their eye looking the same way, the simulation's player there too, and `link`'s far
    /// side staged and ready, its physics a world of its own.
    fn app(link: super::super::DoorLink) -> App {
        let mut sim = SimState::over_placed(doors(&link));
        let me = sim.world.get(FormId::PLAYER_REF).expect("the player's reference");
        (me.cell, me.pos) = (Some(FormId(STREET)), FEET);
        let mut app = App::new();
        app.add_message::<PlaceSwap>()
            .add_message::<StageEvent>()
            .init_resource::<Time<Real>>()
            .insert_resource(Staged { on: true, place: Some(StagedPlace { link, phase: Phase::Ready, since: 0.0, away_since: None }), ..default() })
            .init_resource::<SwapCount>()
            .init_resource::<PhysState>()
            .insert_resource(StagedPhys(Some(Box::default())))
            .insert_resource(Player { heading: 40f32.to_radians(), pitch: -0.2, eye_height: 120.0, feet: FEET, body_eye: None, body_view: None, placed: None })
            .init_resource::<PlayerControl>()
            .init_resource::<PlayerSeat>()
            .insert_resource(OUTSIDE)
            .insert_resource(sim)
            .add_systems(Update, apply_swap);
        app.world_mut().spawn((PlayerCamera, Transform::from_translation(to_bevy(EYE)).with_rotation(look_rotation(40f32.to_radians(), -0.2))));
        app
    }

    /// The crossing through `link`'s door, as `fade::run` sends it.
    fn crossing(link: &super::super::DoorLink) -> PlaceSwap {
        PlaceSwap { from: OUTSIDE, to: link.dest, door: link.door, partner: link.partner, cell: link.cell, feet: link.arrival.0, heading_deg: link.arrival.1, mode: super::super::SwapMode::Cut }
    }

    /// #5771 (playtest should-fix 1): a conversation's speaker in another interior, outdoors
    /// while the place entered is an interior, or in an interior while it is outdoors, is left
    /// behind; one in the place entered, or one with no cell, is not.
    #[test]
    fn a_speaker_in_another_place_is_left_behind() {
        let mut refs = fnv_sim::RefTable::default();
        refs.cell_world.insert(FormId(STREET), FormId(OUTSIDE.world));
        let at = |id: u32, cell: u32| PlacedRef { cell: Some(FormId(cell)), stored_in: Some(FormId(cell)), ..crate::sim::placed_ref(id) };
        refs.refs.extend([at(0x31, 0x11), at(0x32, STREET), at(0x33, 0x12)].map(|p| (p.id, p)));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(refs));
        let world = fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default());
        let left = |id: u32, to: Location| speaker_left_behind(&world, FormId(id), to);
        assert!(!left(0x31, SALOON), "in the saloon entered");
        assert!(left(0x32, SALOON) && left(0x33, SALOON), "on the street, in another interior");
        assert!(!left(0x32, OUTSIDE), "on the street entered");
        assert!(left(0x31, OUTSIDE) && left(0x33, OUTSIDE), "in an interior");
        assert!(!left(0x99, OUTSIDE), "nowhere: not left behind");
    }

    fn camera(app: &mut App) -> Transform {
        let mut q = app.world_mut().query_filtered::<&Transform, With<PlayerCamera>>();
        *q.single(app.world()).expect("the player's camera")
    }

    fn stage_events(app: &App) -> Vec<StageEvent> {
        let m = app.world().resource::<Messages<StageEvent>>();
        m.get_cursor().read(m).copied().collect()
    }

    fn close(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < eps)
    }

    /// #5771: what follows the player through a crossing (the camera, the crosshair's line)
    /// moves as the player does: the eye where the cut puts it, the view turned as the
    /// player's heading is, in game and in Bevy space alike.
    #[test]
    fn the_view_moves_with_the_player_through_the_cut() {
        // The player stood at `feet` facing 40° and arrives at the door's XTEL facing 160°.
        let (feet, heading, arrived, arrival_heading) = ([90.0, 230.0, 10.0], 40f32.to_radians(), [-5000.0, 300.0, -40.0], 160f32.to_radians());
        let cut = PairTransform { from: feet, to: arrived, yaw: heading - arrival_heading };
        assert!(close(cut.point(feet), arrived, 1e-3));
        let eye = [80.0, 260.0, 120.0];
        let mut t = Transform::from_translation(to_bevy(eye)).with_rotation(look_rotation(heading, -0.2));
        carry_camera(&cut, &mut t);
        assert!(close(to_game(t.translation), cut.point(eye), 1e-2));
        // The view looks the way the player now faces, at the same pitch.
        assert!(close(to_game(t.rotation * Vec3::NEG_Z), look_dir(arrival_heading, -0.2), 1e-4), "{:?}", to_game(t.rotation * Vec3::NEG_Z));
        let c = carried(&cut, Crosshair::placed(eye, heading, -0.2, [90.0, 230.0, 100.0]));
        assert!(close(c.dir, look_dir(arrival_heading, -0.2), 1e-4) && close(c.camera, cut.point(eye), 1e-2));
    }

    /// #5771: a crossing into the staged place moves the player there in one frame: feet and
    /// heading at the door's XTEL (the pitch kept), the camera with them, the place and the
    /// simulation's player in the cell entered, one more camera cut counted; and the place
    /// left becomes the staged place, ready, behind the door arrived at and leading back to
    /// the door used (E on it cuts straight back), which nvforever is told of.
    #[test]
    fn a_crossing_moves_the_player_to_the_arrival_and_stages_the_place_left_behind_the_door_arrived_at() {
        let link = saloon();
        let mut app = app(link);
        let swap = crossing(&link);
        app.world_mut().write_message(swap);
        app.update();
        let heading = swap.heading_deg.to_radians();
        let p = *app.world().resource::<Player>();
        assert!(close(p.feet, swap.feet, 1e-3) && p.placed == Some(p.feet), "at the arrival: {:?}", p.feet);
        assert!((p.heading - heading).abs() < 1e-6 && p.pitch == -0.2, "facing the arrival's way, the pitch kept: {} {}", p.heading, p.pitch);
        assert_eq!(*app.world().resource::<Location>(), SALOON);
        assert_eq!(*app.world().resource::<SwapCount>(), SwapCount(1));
        assert!(app.world().resource::<PhysState>().player.is_some(), "the player's character is in the place entered's physics");
        let me = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).expect("the player's reference");
        assert_eq!(me.cell, Some(FormId(swap.cell)));
        assert!(close(me.pos, swap.feet, 1e-3) && (me.rot[2] - heading).abs() < 1e-6, "{:?} {:?}", me.pos, me.rot);
        // The camera at the player's eye there, looking the way the player now faces.
        let cam = camera(&mut app);
        let eye = [swap.feet[0], swap.feet[1], swap.feet[2] + EYE[2] - FEET[2]];
        assert!(close(to_game(cam.translation), eye, 1e-2), "{:?}", to_game(cam.translation));
        assert!(close(to_game(cam.rotation * Vec3::NEG_Z), look_dir(heading, -0.2), 1e-4));
        // The street is staged behind the saloon's inside door, leading back out.
        let back = link.reversed(OUTSIDE, STREET, (BACK, heading_deg([0.0, 0.0, 200f32.to_radians()])));
        let staged = app.world().resource::<Staged>().place.expect("the place left is staged");
        assert_eq!((staged.link, staged.phase, staged.away_since), (back, Phase::Ready, None));
        assert_eq!((back.door, back.partner, back.dest), (0x20, 0x10, OUTSIDE));
        assert!(app.world().resource::<Staged>().ready_door(0x20), "E on the inside door cuts straight back");
        assert_eq!(stage_events(&app), vec![StageEvent::Restaged(back)]);
    }

    /// #5771: a crossing of a door that is not the staged one (staging moved on meanwhile)
    /// moves nothing: the player, the camera, the place, the simulation's player and the
    /// crossings counted stay, and the staged place with them.
    #[test]
    fn a_crossing_of_another_door_than_the_staged_one_moves_nothing() {
        let link = saloon();
        let mut app = app(link);
        let before = camera(&mut app);
        app.world_mut().write_message(PlaceSwap { door: 0x30, partner: 0x31, ..crossing(&link) });
        app.update();
        let p = *app.world().resource::<Player>();
        assert!(p.feet == FEET && p.placed.is_none() && (p.heading - 40f32.to_radians()).abs() < 1e-6, "{p:?}");
        assert_eq!(*app.world().resource::<Location>(), OUTSIDE);
        assert_eq!(*app.world().resource::<SwapCount>(), SwapCount(0));
        assert_eq!(camera(&mut app), before);
        let me = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).expect("the player's reference");
        assert_eq!((me.cell, me.pos), (Some(FormId(STREET)), FEET));
        let staged = app.world().resource::<Staged>().place.expect("still staged");
        assert_eq!((staged.link, staged.phase), (link, Phase::Ready));
        assert!(stage_events(&app).is_empty());
    }

    /// #5580 / #5771: a seamless crossing through `apply_swap` completes the door activation
    /// and notes fighters pursuing the player near the door; stepping straight back through
    /// the partner door before the pursuit is due cancels it immediately.
    #[test]
    fn a_seamless_crossing_notes_a_pursuer_and_stepping_back_cancels_it() {
        use fnv_game::awareness::{Awareness, State, Target};
        use fnv_game::detection::Band;

        let link = saloon();
        let pursuer = FormId(0x30);
        let mut refs = fnv_sim::RefTable::default();
        refs.cell_world.insert(FormId(STREET), FormId(OUTSIDE.world));
        for d in doors(&link) {
            refs.refs.insert(d.id, d);
        }
        refs.refs.insert(
            pursuer,
            PlacedRef {
                sig: *b"ACHR",
                cell: Some(FormId(STREET)),
                stored_in: Some(FormId(STREET)),
                pos: [120.0, 230.0, 0.0],
                ..crate::sim::placed_ref(pursuer.0)
            },
        );
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(refs));
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        {
            let me = sim.world.get(FormId::PLAYER_REF).expect("the player's reference");
            (me.cell, me.pos) = (Some(FormId(STREET)), FEET);
        }
        let mut script = ScriptState::over_no_plugins();
        let mut aw = Awareness { state: State::Combat, ..Default::default() };
        aw.targets.insert(
            FormId::PLAYER_REF,
            Target { band: Band::Detected, value: 100.0, at: FEET, detected: Some(0.0), hidden_since: None },
        );
        script.rt.as_mut().unwrap().game.awareness.actors.insert(pursuer, aw);

        let mut app = app(link);
        app.insert_resource(sim);
        app.insert_resource(script);

        // Cross into the saloon: pursuer outside is noted.
        app.world_mut().write_message(crossing(&link));
        app.update();
        let noted = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.door_pursuit(pursuer);
        assert_eq!(noted, Some(FormId(link.door)), "pursuer outside is noted at the seamless crossing");

        // Step straight back outside through the partner door before the pursuit delay elapses.
        let back = app.world().resource::<Staged>().place.expect("street restaged").link;
        app.world_mut().write_message(PlaceSwap {
            from: SALOON,
            to: OUTSIDE,
            door: back.door,
            partner: back.partner,
            cell: back.cell,
            feet: back.arrival.0,
            heading_deg: back.arrival.1,
            mode: super::super::SwapMode::Cut,
        });
        app.update();
        let after_back = app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.door_pursuit(pursuer);
        assert_eq!(after_back, None, "stepping back into the staged place cancels the pending pursuit immediately");
    }
}
