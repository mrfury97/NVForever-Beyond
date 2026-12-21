//! After an arm-wrestling bout [design]: the winner cheers and the loser looks beaten, the
//! player's own body and the opponent's (the Settler, or the other player's puppet) both,
//! while the camera stands in front of the pair; then the screen fades through black back
//! to the player's own view. Only the arm-wrestling part of what a minigame end view needs:
//! the bout's own screen (`nvf_play::armwrestle`) writes [`ArmEnded`] once its player is up.
//!
//! - **Waiting for the pair** ([`Phase::Hold`]): the opponent's getting-off clip runs longer
//!   than the player's, so the end view starts once no body of the pair is on its chair, at
//!   most [`HOLD_MAX`] s on; the camera keeps the bout's last frame meanwhile [design].
//! - **The reactions** ([`react`]): the winner cheers, the other looks beaten, [`PASSES`]
//!   passes of the clip; the player's own on its third-person body (a script idle), the
//!   opponent's on its rig [observed: `fnvtool esm decode --edid` on the IDLE records `LooseCheeringBothArmsUp`,
//!   `LooseStandingMourning` and `LooseHandsOnHip`: the clips' files, `fnvtool esm decode`].
//!   Which idle reads as "beaten" is [design]: the base game has no idle named for losing.
//! - **The camera** ([`camera`]): in front of the player, turned out from the table to stand
//!   square across the line through the two chairs ([`facing_out`]), so the player and the
//!   opponent standing up from the far chair are side by side with the table behind
//!   [design]; kept clear of walls; it runs after the transforms are propagated and writes
//!   the camera's global transform itself, so it wins over the match's camera.
//! - **Leaving** [design]: after [`TIMED`] s the screen fades to black over [`FADE_OUT`],
//!   stays black [`HOLD`] s and comes back over [`FADE_IN`] in the view the player had before
//!   the match (`nvf_play::armwrestle::ArmEndHold` lets that view go).
//!
//! Left out of this port: an end view for a player who only watched the match, and the
//! search for a side of the pair no onlooker stands in.
//!
//! Log lines start `arm end:`.

use crate::idles::{ActorIdle, PlayerIdles};
use crate::limbs::ActorRig;
use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use fnv_actor::idle_play::{IdleKeys, IdlePlay};
use fnv_game::armwrestle_table::stool_spot;
use fnv_game::idles::IdleSource;
use nvf_assets::actor::{bind_clip, ActorCtx, ActorParts};
use nvf_assets::model::ModelCtx;
use nvf_play::armwrestle::{ArmEnded, ArmEndHold};
use nvf_play::control::{BodyView, Portrait};
use nvf_play::player::Player;
use nvf_play::space;
use nvf_play::PlayerCamera;
use std::sync::Arc;

/// The winner's clip [observed: IDLE `LooseCheeringBothArmsUp` MODL].
pub const CHEER: &str = "meshes\\characters\\_male\\idleanims\\cheeringbotharmsup.kf";
/// The cheer if that one does not load: `LooseCheeringOneArmUp` [observed: its MODL; hypothesis:
/// in the same folder].
pub const CHEER_FALLBACK: &str = "meshes\\characters\\_male\\idleanims\\cheeringonearmup.kf";
/// The loser's clip [observed: IDLE `LooseStandingMourning` MODL; design: the pick].
pub const DEFEAT: &str = "meshes\\characters\\_male\\idleanims\\standingmourning.kf";
/// The loser's if that one does not load [observed: IDLE `LooseHandsOnHip` MODL].
pub const DEFEAT_FALLBACK: &str = "meshes\\characters\\_male\\idleanims\\handsonhip.kf";
/// Passes of either clip [design: two of each cover the few seconds the end view stays].
const PASSES: u32 = 2;
/// How long the end view stays before the fade back, real seconds [design].
pub const TIMED: f32 = 3.5;
/// Seconds to black, held black, and back [design].
pub const FADE_OUT: f32 = 0.4;
pub const HOLD: f32 = 0.15;
pub const FADE_IN: f32 = 0.6;
/// The longest the end view waits for the pair to stand (seconds) [design: past the chair
/// exit clips' 3.3 s].
pub const HOLD_MAX: f32 = 5.0;
/// How long a reaction waits for its clip to be read on a worker thread, or for its body to
/// be drawn and off its chair, seconds [engineering choice].
const CLIP_WAIT: f32 = 2.0;
const BODY_WAIT: f32 = 4.0;

/// The end view's camera in front of the player: turned a little to its left so the
/// opponent standing beside is seen too, looking a little down [design].
pub const END_VIEW: Portrait = Portrait { yaw: 0.35, distance: 150.0, drop: 30.0, pitch: 0.12, shift: 0.0 };
/// [`END_VIEW`] a little further back and aimed a little higher, so both the player and the
/// opponent beside them fit, the winner's fists up to the feet [observed: in game, the
/// Settler's cheering fists past the top of the frame at END_VIEW's distance and drop]
/// [design: not much further, or the camera stands behind the doorframe south of the table].
pub const ARM_VIEW: Portrait = Portrait { distance: 160.0, drop: 20.0, ..END_VIEW };
/// How far the aim moves from the player toward the far chair (game units): the opponent
/// stands up beside it, about twice that from the player, so the aim is near the pair's
/// middle [design].
pub const ARM_CENTER: f32 = 35.0;

/// What a body of the pair does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Cheer,
    Defeat,
}

impl Mood {
    /// The winner cheers, the other side looks beaten.
    pub fn of(won: bool) -> Mood {
        if won {
            Mood::Cheer
        } else {
            Mood::Defeat
        }
    }

    /// The clips to try, in order.
    pub fn clips(self) -> [&'static str; 2] {
        match self {
            Mood::Cheer => [CHEER, CHEER_FALLBACK],
            Mood::Defeat => [DEFEAT, DEFEAT_FALLBACK],
        }
    }
}

/// A body at the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// This player.
    Me,
    /// Another player (its co-op id): its puppet on this screen.
    Peer(u8),
    /// An NPC (its reference).
    Npc(u32),
}

/// The bodies of a bout that ended and what each does: this player by whether it won, the
/// opponent (the stranger, or the other player's puppet) the other way.
pub fn reactions(e: &ArmEnded) -> Vec<(Who, Mood)> {
    let mut v = vec![(Who::Me, Mood::of(e.won))];
    v.extend(e.opponent.map(|r| (Who::Npc(r), Mood::of(!e.won))));
    v.extend(e.peer.map(|p| (Who::Peer(p), Mood::of(!e.won))));
    v
}

/// Where the end view is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Phase {
    #[default]
    Off,
    /// Waiting for the pair to stand (real seconds since it began).
    Hold { since: f32 },
    /// The result shows.
    Result { since: f32 },
    /// Going to black.
    FadeOut { since: f32 },
    /// Black, then coming back (since black was reached).
    FadeIn { since: f32 },
}

/// How black the screen is (0 to 1) in `phase` at real time `now`.
pub fn black(phase: Phase, now: f32) -> f32 {
    match phase {
        Phase::FadeOut { since } => ((now - since) / FADE_OUT).clamp(0.0, 1.0),
        Phase::FadeIn { since } => (1.0 - (now - since - HOLD) / FADE_IN).clamp(0.0, 1.0),
        _ => 0.0,
    }
}

/// The chairs' places on the floor (game x and y), seat 0 and 1.
fn arm_seats() -> [[f32; 2]; 2] {
    let at = |s: u8| {
        let p = stool_spot(s).0;
        [p[0], p[1]]
    };
    [at(0), at(1)]
}

/// The heading the player turns to for the end view (game space, 0 faces +y): the one that
/// stands [`END_VIEW`]'s camera straight across the line through the two chairs (`seats`), on
/// the player's side of the table, so the player and the opponent standing up from the far
/// chair are side by side in the shot with the table between them behind [design: along the
/// line out from the table the camera stood inside the cheering opponent; he stands up
/// beside his chair, on the chairs' line]. `None` when the chairs share a spot.
pub fn facing_out(table: [f32; 2], seats: [[f32; 2]; 2], feet: [f32; 2]) -> Option<f32> {
    let (ax, ay) = (seats[1][0] - seats[0][0], seats[1][1] - seats[0][1]);
    let len = ax.hypot(ay);
    if len < 1.0 {
        return None;
    }
    // Square to the chairs' line, toward the player's side.
    let (mut px, mut py) = (-ay / len, ax / len);
    if px * (feet[0] - table[0]) + py * (feet[1] - table[1]) < 0.0 {
        (px, py) = (-px, -py);
    }
    Some(px.atan2(py) - END_VIEW.yaw)
}

/// The point the end view aims at in place of the player's eye: moved [`ARM_CENTER`] along
/// the chairs' line toward the chair further from `feet`.
pub fn middle(eye: [f32; 3], seats: [[f32; 2]; 2], feet: [f32; 2]) -> [f32; 3] {
    let d = |s: [f32; 2]| (s[0] - feet[0]).hypot(s[1] - feet[1]);
    let (near, far) = if d(seats[0]) <= d(seats[1]) { (seats[0], seats[1]) } else { (seats[1], seats[0]) };
    let (ax, ay) = (far[0] - near[0], far[1] - near[1]);
    let len = ax.hypot(ay);
    if len < 1.0 {
        return eye;
    }
    [eye[0] + ax / len * ARM_CENTER, eye[1] + ay / len * ARM_CENTER, eye[2]]
}

/// The camera (game space) and the point it looks at, for an aim `eye` and a player facing
/// `heading`.
pub fn end_camera_of(view: Portrait, eye: [f32; 3], heading: f32) -> ([f32; 3], [f32; 3]) {
    let (at, ..) = view.spot(eye, heading);
    (at, [eye[0], eye[1], eye[2] - view.drop])
}

/// A reaction waiting for its clip or its body.
#[derive(Debug, Clone, Copy)]
struct Pending {
    who: Who,
    mood: Mood,
    since: f32,
}

#[derive(Resource, Default)]
pub struct ArmEnd {
    pub phase: Phase,
    ended: Option<ArmEnded>,
    pending: Vec<Pending>,
    /// This player's own reaction: its serial on the third-person body.
    own: Option<u32>,
    /// The heading the player was turned to for this result.
    face: Option<f32>,
}

#[derive(Component)]
struct Blackout;

pub struct ArmEndPlugin;

impl Plugin for ArmEndPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ArmEnd>()
            .add_systems(Startup, spawn_blackout)
            .add_systems(Update, (begin, hold, stand, step, react).chain().before(nvf_play::player::BodySet).before(crate::idles::drive))
            .add_systems(
                PostUpdate,
                (camera, blackout)
                    .chain()
                    .after(TransformSystems::Propagate)
                    .before(VisibilitySystems::UpdateFrusta)
                    .run_if(
                        |s: Option<Res<nvf_play::armwrestle::ArmScreen>>,
                         e: Option<Res<nvf_play::armwrestle::ArmEndHold>>| {
                            s.is_some_and(|s| s.0.is_some() || s.is_changed())
                                || e.is_some_and(|e| e.0 || e.is_changed())
                        },
                    ),
            );
    }
}

fn spawn_blackout(mut commands: Commands) {
    commands.spawn((
        Name::new("Arm wrestling end blackout"),
        Blackout,
        Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Px(0.0), width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
        BackgroundColor(Color::BLACK.with_alpha(0.0)),
        GlobalZIndex(i32::MAX - 8),
        Visibility::Hidden,
    ));
}

/// A bout ended and its player is up: the end view waits for the pair to stand.
fn begin(real: Res<Time<Real>>, mut st: ResMut<ArmEnd>, mut ended: MessageReader<ArmEnded>, mut hold: ResMut<ArmEndHold>, mut pi: Option<ResMut<PlayerIdles>>, (mut parts, mut models): (ResMut<ActorParts>, ModelCtx)) {
    let now = real.elapsed_secs();
    for e in ended.read() {
        info!("arm end: the bout at {:08X} ended, this player {}; waiting for the pair to stand", e.table, if e.won { "won" } else { "lost" });
        stop_own(&mut st, pi.as_deref_mut());
        st.pending = reactions(e).into_iter().map(|(who, mood)| Pending { who, mood, since: now }).collect();
        st.ended = Some(*e);
        st.face = None;
        st.phase = Phase::Hold { since: now };
        if !hold.0 {
            hold.0 = true;
        }
        // Their clips are read on a worker thread now, so they are there when it starts.
        let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
        for path in [CHEER, DEFEAT] {
            ctx.clip_ready(path);
        }
    }
}

/// The pair stands: no body of it on its chair any more, or the longest wait is over.
fn hold(real: Res<Time<Real>>, mut st: ResMut<ArmEnd>, coop: Option<Res<crate::coop::Coop>>, rigs: Query<(&ActorRig, Has<crate::furniture::OnFurniture>)>) {
    let Phase::Hold { since } = st.phase else { return };
    let now = real.elapsed_secs();
    let Some(e) = st.ended else {
        st.phase = Phase::Off;
        return;
    };
    let seated = reactions(&e).into_iter().find_map(|(who, _)| {
        let r = match who {
            Who::Me => return None,
            Who::Peer(p) => coop.as_deref()?.puppet_reference(p),
            Who::Npc(r) => r,
        };
        rigs.iter().any(|(g, on)| g.reference == r && on).then_some(r)
    });
    let waited = now - since;
    if seated.is_some() && waited < HOLD_MAX {
        return;
    }
    match seated {
        Some(r) => info!("arm end: {r:08X} still on its chair after {waited:.1} s; the end view anyway"),
        None => info!("arm end: the pair are up after {waited:.1} s; the end view"),
    }
    st.phase = Phase::Result { since: now };
}

/// This player turns out from the table once the end view starts, to face the camera
/// ([`facing_out`]).
fn stand(st: Res<ArmEnd>, sim: Option<Res<nvf_play::sim::SimState>>, mut player: Option<ResMut<Player>>, mut done: Local<Option<f32>>) {
    let Phase::Result { since } = st.phase else {
        *done = None;
        return;
    };
    if *done == Some(since) {
        return;
    }
    *done = Some(since);
    let (Some(player), Some(sim), Some(e)) = (player.as_deref_mut(), sim.as_deref(), st.ended) else { return };
    // Leave the downward match angle behind when the pair stand up.
    player.pitch = 0.0;
    if let Some(t) = sim.world.peek(fnv_sim::FormId(e.table)) {
        if let Some(h) = facing_out([t.pos[0], t.pos[1]], arm_seats(), [player.feet[0], player.feet[1]]) {
            player.heading = h;
            info!("arm end: this player turns out from the table, heading {:.0} deg", h.to_degrees());
        }
    }
}

/// The phases on: the result's time is up, the fade, the end.
fn step(real: Res<Time<Real>>, mut st: ResMut<ArmEnd>, mut hold: ResMut<ArmEndHold>, mut pi: Option<ResMut<PlayerIdles>>) {
    let now = real.elapsed_secs();
    match st.phase {
        Phase::Result { since } if now - since >= TIMED => {
            info!("arm end: the end view is over; fading to black");
            st.phase = Phase::FadeOut { since: now };
        }
        Phase::FadeOut { since } if now - since >= FADE_OUT => {
            st.phase = Phase::FadeIn { since: now };
            stop_own(&mut st, pi.as_deref_mut());
            // Return to the player’s previous view while the screen is black.
            hold.0 = false;
            info!("arm end: black; back to the player's view");
        }
        Phase::FadeIn { since } if now - since >= HOLD + FADE_IN => {
            st.phase = Phase::Off;
            st.ended = None;
            st.pending.clear();
            st.face = None;
        }
        _ => {}
    }
}

/// This player's reaction ends (fading out), if it still plays.
fn stop_own(st: &mut ArmEnd, pi: Option<&mut PlayerIdles>) {
    let (Some(serial), Some(pi)) = (st.own.take(), pi) else { return };
    if let Some(c) = pi.third.cur.as_mut().filter(|c| c.serial == serial && !c.play.ended()) {
        c.play.stop();
    }
}

/// Start the reactions asked for, once the result shows, their clip is read and their body
/// is there and off its chair.
#[allow(clippy::too_many_arguments)]
fn react(
    mut commands: Commands,
    real: Res<Time<Real>>,
    mut st: ResMut<ArmEnd>,
    mut pi: Option<ResMut<PlayerIdles>>,
    coop: Option<Res<crate::coop::Coop>>,
    (mut parts, mut models): (ResMut<ActorParts>, ModelCtx),
    mut rigs: Query<(Entity, &ActorRig, Option<&mut ActorIdle>, Has<crate::furniture::OnFurniture>)>,
) {
    if st.pending.is_empty() || !matches!(st.phase, Phase::Result { .. }) {
        return;
    }
    let now = real.elapsed_secs();
    let st = &mut *st;
    let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
    let mut waiting = Vec::new();
    for p in std::mem::take(&mut st.pending) {
        let [first, second] = p.mood.clips();
        if !ctx.clip_ready(first) && now - p.since < CLIP_WAIT {
            waiting.push(p);
            continue;
        }
        let Some((path, clip)) = [first, second].into_iter().find_map(|c| Some((c, ctx.clip(c)?))) else {
            warn!("arm end: no clip for {:?} loads ({first}, {second})", p.mood);
            continue;
        };
        let play = || IdlePlay::new(IdleKeys::read(clip.start, clip.stop, &clip.text_keys), Some(PASSES));
        let reference = match p.who {
            Who::Me => {
                let Some(pi) = pi.as_deref_mut() else { continue };
                st.own = Some(pi.third.start_clip(IdleSource::Script, clip.clone(), play()));
                info!("arm end: this player plays {path}");
                continue;
            }
            Who::Peer(id) => match coop.as_deref().map(|c| c.puppet_reference(id)) {
                Some(r) => r,
                None => continue,
            },
            Who::Npc(r) => r,
        };
        // Not while it gets up from its chair: over the getting-off clip the standing clip
        // popped it upright and slid it [observed: the Settler, in game].
        if rigs.iter().any(|(_, g, _, on)| g.reference == reference && on) && now - p.since < BODY_WAIT {
            waiting.push(p);
            continue;
        }
        let Some((e, rig, idle, _)) = rigs.iter_mut().find(|(_, r, ..)| r.reference == reference) else {
            if now - p.since < BODY_WAIT {
                waiting.push(p);
            } else {
                info!("arm end: {:?} ({reference:08X}) is not drawn; no {:?}", p.who, p.mood);
            }
            continue;
        };
        let bound = Arc::new(bind_clip(&rig.skel, clip.clone()));
        match idle {
            Some(mut i) => {
                i.0.start_clip(IdleSource::Script, bound, play());
            }
            None => {
                let mut i = ActorIdle::default();
                i.0.start_clip(IdleSource::Script, bound, play());
                commands.entity(e).insert(i);
            }
        }
        info!("arm end: {:?} ({reference:08X}) plays {path}", p.who);
    }
    st.pending = waiting;
}

/// The end view: in front of this player, the pair framed (module notes).
#[allow(clippy::too_many_arguments)]
fn camera(
    st: Res<ArmEnd>,
    end_hold: Option<Res<ArmEndHold>>,
    player: Option<Res<Player>>,
    body: Option<Res<BodyView>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    mut cams: Query<(&mut Transform, &mut GlobalTransform, Has<ChildOf>), With<PlayerCamera>>,
    (mut last, mut frozen): (Local<Option<GlobalTransform>>, Local<Option<GlobalTransform>>),
) {
    let Ok((mut t, mut g, parented)) = cams.single_mut() else { return };
    // Waiting for the pair to stand (including the hand-off frame before `begin` runs):
    // the bout's last frame, held.
    let holding = matches!(st.phase, Phase::Hold { .. }) || (st.phase == Phase::Off && end_hold.as_deref().is_some_and(|h| h.0));
    if holding {
        let f = *frozen.get_or_insert_with(|| last.unwrap_or(*g));
        *g = f;
        if !parented {
            *t = f.compute_transform();
        }
        return;
    }
    *frozen = None;
    *last = Some(*g);
    // The result and the fade out; once the black has been reached the player's own view is
    // back (the game's camera).
    if !matches!(st.phase, Phase::Result { .. } | Phase::FadeOut { .. }) {
        return;
    }
    let (Some(p), Some(e)) = (player, st.ended) else { return };
    let eye = body.as_deref().and_then(BodyView::portrait_eye).unwrap_or_else(|| p.eye());
    let feet = [p.feet[0], p.feet[1]];
    let table = sim.as_deref().and_then(|s| s.world.peek(fnv_sim::FormId(e.table))).map(|t| [t.pos[0], t.pos[1]]);
    let heading = table.and_then(|tb| facing_out(tb, arm_seats(), feet)).unwrap_or(p.heading);
    let aim = middle(eye, arm_seats(), feet);
    let (at, look) = end_camera_of(ARM_VIEW, aim, heading);
    let (at, look) = (space::to_bevy(at), space::to_bevy(look));
    let at = match phys.as_deref_mut() {
        Some(phys) => crate::death_cam::clear(phys, look, at),
        None => at,
    };
    let want = Transform::from_translation(at).looking_at(look, Vec3::Y);
    // Cuts straight to its view: eased from the game's own camera, the first frames showed a
    // high corner view of the player getting up [observed: two-player play].
    if !want.translation.is_finite() || !want.rotation.is_finite() {
        return;
    }
    *t = want;
    // After propagation: the camera is a root, so its global transform is its own.
    if !parented {
        *g = GlobalTransform::from(want);
    }
}

fn blackout(real: Res<Time<Real>>, st: Res<ArmEnd>, mut q: Query<(&mut BackgroundColor, &mut Visibility), With<Blackout>>) {
    let f = black(st.phase, real.elapsed_secs());
    for (mut c, mut v) in &mut q {
        let want = if f > 0.0 { Visibility::Inherited } else { Visibility::Hidden };
        if *v != want {
            *v = want;
        }
        if f > 0.0 {
            c.0 = Color::BLACK.with_alpha(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(won: bool, opponent: Option<u32>, peer: Option<u8>) -> ArmEnded {
        ArmEnded { table: 0xFF7F_A000, won, opponent, peer }
    }

    #[test]
    fn the_winner_cheers_and_the_other_looks_beaten() {
        let won = reactions(&ended(true, Some(0x0010_4F08), None));
        assert_eq!(won, vec![(Who::Me, Mood::Cheer), (Who::Npc(0x0010_4F08), Mood::Defeat)]);
        let lost = reactions(&ended(false, None, Some(2)));
        assert_eq!(lost, vec![(Who::Me, Mood::Defeat), (Who::Peer(2), Mood::Cheer)]);
        assert_eq!(reactions(&ended(true, None, None)), vec![(Who::Me, Mood::Cheer)]);
        assert_ne!(Mood::Cheer.clips(), Mood::Defeat.clips());
    }

    #[test]
    fn the_screen_goes_black_and_comes_back() {
        assert_eq!(black(Phase::Off, 5.0), 0.0);
        assert_eq!(black(Phase::Result { since: 0.0 }, 5.0), 0.0);
        assert_eq!(black(Phase::FadeOut { since: 1.0 }, 1.0), 0.0);
        assert!((black(Phase::FadeOut { since: 1.0 }, 1.0 + FADE_OUT) - 1.0).abs() < 1e-4);
        assert!((black(Phase::FadeIn { since: 2.0 }, 2.0 + HOLD) - 1.0).abs() < 1e-4, "held black");
        assert!(black(Phase::FadeIn { since: 2.0 }, 2.0 + HOLD + FADE_IN / 2.0) < 1.0);
        assert!(black(Phase::FadeIn { since: 2.0 }, 2.0 + HOLD + FADE_IN).abs() < 1e-4);
    }

    /// The player turns to stand square across the chairs' line, on its own side of the
    /// table: the camera, turned [`END_VIEW`]'s yaw off, comes out square to the line.
    #[test]
    fn the_player_turns_out_square_to_the_chairs() {
        // Chairs west and east of a table at the origin; the player stands to its south.
        let seats = [[-35.0, 0.0], [35.0, 0.0]];
        let h = facing_out([0.0, 0.0], seats, [-35.0, -60.0]).unwrap();
        // South is heading pi (0 faces +y).
        assert!((h + END_VIEW.yaw - std::f32::consts::PI).abs() < 1e-4 || (h + END_VIEW.yaw + std::f32::consts::PI).abs() < 1e-4, "{h}");
        // From the north side the other way round.
        let n = facing_out([0.0, 0.0], seats, [-35.0, 60.0]).unwrap();
        assert!((n + END_VIEW.yaw).abs() < 1e-4, "{n}");
        assert_eq!(facing_out([0.0, 0.0], [[1.0, 1.0], [1.0, 1.0]], [0.0, 0.0]), None, "chairs on one spot");
    }

    #[test]
    fn the_aim_moves_toward_the_far_chair() {
        let seats = [[-35.0, 0.0], [35.0, 0.0]];
        let eye = [-35.0, -20.0, 100.0];
        let m = middle(eye, seats, [-35.0, -20.0]);
        assert!((m[0] - (eye[0] + ARM_CENTER)).abs() < 1e-4 && m[1] == eye[1] && m[2] == eye[2]);
        let from_east = middle([35.0, -20.0, 100.0], seats, [35.0, -20.0]);
        assert!((from_east[0] - (35.0 - ARM_CENTER)).abs() < 1e-4);
        assert_eq!(middle(eye, [[1.0, 1.0], [1.0, 1.0]], [0.0, 0.0]), eye);
    }

    #[test]
    fn the_camera_stands_in_front_looking_back_at_the_chest() {
        let eye = [0.0, 0.0, 100.0];
        let (at, look) = end_camera_of(ARM_VIEW, eye, 0.0);
        assert_eq!(look, [0.0, 0.0, 100.0 - ARM_VIEW.drop]);
        let dist = (at[0] - look[0]).hypot(at[1] - look[1]);
        assert!(dist > 100.0 && dist <= ARM_VIEW.distance + 1.0, "{dist}");
    }

    #[test]
    fn end_view_releases_the_camera_hold_at_black() {
        let mut app = App::new();
        app.insert_resource(Time::<Real>::default())
            .insert_resource(ArmEnd { phase: Phase::Hold { since: 0.0 }, ended: Some(ended(true, Some(0x0010_4F08), None)), ..default() })
            .insert_resource(ArmEndHold(true))
            .add_systems(Update, step);

        app.update();
        assert!(app.world().resource::<ArmEndHold>().0);

        app.world_mut().resource_mut::<ArmEnd>().phase = Phase::Result { since: 0.0 };
        app.update();
        assert!(app.world().resource::<ArmEndHold>().0);

        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(TIMED + 0.1));
        app.update();
        assert!(matches!(app.world().resource::<ArmEnd>().phase, Phase::FadeOut { .. }));
        assert!(app.world().resource::<ArmEndHold>().0);

        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(FADE_OUT + 0.1));
        app.update();
        assert!(matches!(app.world().resource::<ArmEnd>().phase, Phase::FadeIn { .. }));
        assert!(!app.world().resource::<ArmEndHold>().0);

        // FadeIn completes -> Off.
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f32(HOLD + FADE_IN + 0.1));
        app.update();
        assert_eq!(app.world().resource::<ArmEnd>().phase, Phase::Off);
        assert!(!app.world().resource::<ArmEndHold>().0);
    }

    #[test]
    fn camera_freezes_last_frame_across_handoff_before_begin_runs() {
        let mut app = App::new();
        let overhead = Transform::from_xyz(349.0, 3612.0, -323.0);
        let snapped = Transform::from_xyz(300.0, 3580.0, -290.0);
        let cam = app.world_mut().spawn((PlayerCamera, overhead, GlobalTransform::from(overhead))).id();
        app.init_resource::<ArmEnd>()
            .init_resource::<ArmEndHold>()
            .add_systems(Update, camera);

        // Frame T_up - 1: bout camera is active (`ArmEnd` Off, `ArmEndHold` false); `last` records overhead.
        app.update();
        assert_eq!(app.world().get::<Transform>(cam).unwrap().translation, overhead.translation);

        // Frame T_up: `leave` sets `ArmEndHold(true)` before `armwrestle_end::begin` runs next frame,
        // and the regular camera snaps `*t`/`*g` to `snapped`. `camera` must hold `overhead`, not `snapped`.
        app.world_mut().resource_mut::<ArmEndHold>().0 = true;
        *app.world_mut().get_mut::<Transform>(cam).unwrap() = snapped;
        *app.world_mut().get_mut::<GlobalTransform>(cam).unwrap() = GlobalTransform::from(snapped);
        app.update();
        assert_eq!(app.world().get::<Transform>(cam).unwrap().translation, overhead.translation);
        assert_eq!(app.world().get::<GlobalTransform>(cam).unwrap().translation(), overhead.translation);
    }
}
