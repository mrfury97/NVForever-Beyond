//! Arm wrestling at the Prospector Saloon: a bout against the Goodsprings Settler at a table
//! NVForever places in the saloon, in the casino games' HUD. The bout itself (the meter,
//! taps, Strength) is `fnv_game::armwrestle`; the table, its chairs and the opponent's coming
//! and going are `fnv_game::armwrestle_table` [design; the original game has no arm
//! wrestling].
//!
//! - **Only with the Extra co-op games on** (`crate::extra_games`): this plugin tells the
//!   game each frame whether they are (`fnv_game::Game::extra_games`), which makes the table
//!   or takes it away; with them off nothing here finds a table, offers a seat or draws a
//!   card, and a player seated when they go off is stood up.
//! - **The table**: a plank workbench with a chair either side at the east end of the back
//!   hall, made by the game when the saloon loads (`armwrestle_table::ensure`); found here
//!   ([`ArmTable`]) through `armwrestle_table::find`.
//! - **Sitting down** on either chair (the furniture's own activation) opens the bout's
//!   card ([`Page::Offer`]). The other chair is the opponent's.
//! - **The opponent** (one player alone): the Goodsprings Settler
//!   (`armwrestle_table::opponent`, found by editor ID). The game calls him over when a player sits at the table
//!   with nobody across and he is about; he walks there and sits through his AI. The card
//!   waits for him to sit ([`Foe`]); his Strength is his own. When he is not about (asleep,
//!   gone, in a fight) the card says nobody is free, and the player gets up.
//! - **The bout** ([`Page::Bout`]): a countdown, then the one tap key ([`TAP`]); the meter's
//!   lean is shown under one centred prompt. The opponent taps as
//!   `fnv_game::armwrestle::NpcTapper`. The game stays in play under it (the world goes on,
//!   which is what lets the Settler walk over); the seat holds the player
//!   (`PlayerSeat::game`: no movement key is the way up by itself, [`WALK_AWAY`] is read here).
//! - **The end** ([`Page::Result`]): for a win the Strength highlight
//!   (`flourish::Highlight::ArmWrestle`) first, then ([`board_after`]) the leaderboard;
//!   [`RESULT_HOLD`] after it the player gets up (against another player both at the winner's
//!   time, so they rise together), the game lets the Settler go back to his package, and the
//!   end view (nvforever `match_end`) shows the winner cheering.
//! - **Co-op** (`crate::armwrestle_coop`): the match is the host's. This screen sits the
//!   player down (`ArmSeat::at`, its side the chair's), sends its taps (`ArmSeat::taps`), asks
//!   for a bout against the opponent once he sits (`ArmSeat::want_npc`) and draws the bout it
//!   is sent (`ArmSeat::bout`) instead of running its own. Two players on the two chairs
//!   wrestle each other.
//!
//! Log lines start `arm wrestle:`.

use crate::armwrestle_coop::{seed, ArmBodies, ArmSeat, Wrestler};
use crate::bindings::{Bindings, Control, ControlInput};
use crate::casino_hud::{row, CardText, CasinoFaces};
use crate::coop_tables::Tables;
use crate::extra_games::{self, ExtraGames};
use crate::furniture::PlayerSeat;
use crate::pause::AidTime;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::{PlaySet, PlayState};
use bevy::prelude::*;
use fnv_game::armwrestle::{Bout, NpcTapper, Phase};
use fnv_game::armwrestle_table as at;
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};

/// The saloon, cell GSProspectorSaloonInterior [observed: `fnvtool esm decode --edid GSProspectorSaloonInterior`].
pub const CELL: &str = at::SALOON_EDID;
/// The tap key [design: one key for everyone, Jump's (Space, A on a controller); jumping is
/// off while seated, `PlayerSeat::game`].
pub const TAP: Control = Control::Jump;
/// The key the card names for the way up [design: a step back, as getting up from any seat
/// is the movement keys].
pub const LEAVE: Control = Control::Back;
/// The movement keys: any of them gets the player up from the table's chair (Jump is the tap
/// and does not) [design].
pub const WALK_AWAY: [Control; 4] = [Control::Forward, Control::Back, Control::SlideLeft, Control::SlideRight];
/// Seconds the result shows before the player gets up [design].
pub const RESULT_HOLD: f32 = 2.6;

/// Seconds after the bout's end before the leaderboard shows: after a win the YOU WIN
/// highlight plays out first (`flourish::LIFE`) [design: the leaderboard
/// plays after the YOU WIN animation]; a loss has no highlight.
pub fn board_after(won: bool) -> f32 {
    if won {
        crate::flourish::LIFE
    } else {
        0.0
    }
}
/// Frames between looks for the table while in the saloon without it.
const LOOK_EVERY: u32 = 30;

/// The table and its chairs, once found.
#[derive(Resource, Default, Debug, Clone)]
pub struct ArmTable {
    pub table: Option<FormId>,
    pub stools: [Option<FormId>; 2],
}

impl ArmTable {
    /// Which of the chairs `r` is (0 or 1).
    pub fn stool_index(&self, r: u32) -> Option<usize> {
        self.stools.iter().position(|s| s.is_some_and(|s| s.0 == r))
    }
}

/// Where a bout is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Seated: waiting for the opponent, then start a bout or leave.
    Offer,
    /// Counting down or pulling.
    Bout,
    /// Settled: the result shows, then the player gets up.
    Result,
}

/// The opponent, as the card sees him.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Foe {
    /// Sent to the other chair (or about to be), not yet on it.
    Coming,
    /// On the other chair.
    Seated,
    /// Not sent there and not about: nobody to wrestle.
    Away,
}

/// What the card shows of the opponent: `called` is the chair he was sent to (if any),
/// `seated` whether he sits on it, `available` whether he could be called.
pub fn foe(other: FormId, called: Option<FormId>, seated: bool, available: bool) -> Foe {
    match called {
        Some(s) if s == other && seated => Foe::Seated,
        Some(s) if s == other => Foe::Coming,
        // Not called yet (the game calls him once the player sits): coming while he is about.
        None if available => Foe::Coming,
        _ => Foe::Away,
    }
}

/// The bout at the table, while this player is seated at it.
#[derive(Debug, Clone)]
pub struct Arm {
    /// This player's chair and the opponent's.
    pub stool: FormId,
    pub other: FormId,
    pub page: Page,
    pub bout: Option<Bout>,
    /// The NPC's tapping (one player alone).
    pub npc: Option<NpcTapper>,
    /// The opponent's reference once he sits, his name and Strength.
    pub foe: Option<FormId>,
    pub foe_name: String,
    pub foe_strength: f32,
    /// The opponent is another player (its co-op id): both get up together, and its
    /// puppet reacts in the end view.
    pub foe_player: Option<u8>,
    pub foe_state: Foe,
    /// When he sat down (aid seconds).
    pub foe_seated_at: Option<f32>,
    /// This player's side (0 alone: whoever sat first).
    pub side: u8,
    pub player_strength: f32,
    /// Getting up was asked (the bout over or left).
    pub leaving: bool,
    pub left_at: Option<f32>,
    /// When the card opened (aid seconds).
    pub opened: f32,
}

impl Arm {
    /// The winner's side, once settled.
    pub fn winner(&self) -> Option<u8> {
        self.bout.as_ref().and_then(|b| b.winner)
    }

    /// Whether this player won, once settled.
    pub fn won(&self) -> Option<bool> {
        self.winner().map(|w| w == self.side)
    }
}

#[derive(Resource, Default)]
pub struct ArmScreen(pub Option<Arm>);

/// The end of a bout for the end view (nvforever `match_end`): the table, whether this
/// player won and the opponent's reference; written once the player is up.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmEnded {
    pub table: u32,
    pub won: bool,
    /// The NPC opponent's reference.
    pub opponent: Option<u32>,
    /// The other player's co-op id, when it was a player.
    pub peer: Option<u8>,
}

/// The end view (nvforever `armwrestle_end`) holds the third-person view after the table's
/// screen has closed: the player's body shows it cheering or beaten, and the view it had
/// before the match comes back once this is false again.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmEndHold(pub bool);

#[derive(Component)]
struct ArmRoot;

pub struct ArmWrestlePlugin;

impl Plugin for ArmWrestlePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ArmTable>()
            .init_resource::<ArmScreen>()
            .init_resource::<ArmEndHold>()
            .add_message::<ArmEnded>()
            // Before the scripts, as the minigames' `open` (#7899): this frame's scripts see the
            // Extra games' switch and the seated card's state.
            .add_systems(Update, (gate, look, open).chain().after(PlaySet::Activation).before(PlaySet::Scripts))
            .add_systems(
                Update,
                (watch_foe, keys, step, draw)
                    .chain()
                    .in_set(PlaySet::Ui)
                    .run_if(|s: Res<ArmScreen>, e: Res<ArmEndHold>| {
                        s.0.is_some() || s.is_changed() || e.0
                    }),
            )
            .add_systems(Update, (leave, match_camera).chain().after(PlaySet::Ui));
    }
}

/// Tells the game whether the Extra co-op games are on (`fnv_game::Game::extra_games`: it
/// makes the table, or takes it away) and logs each change [design].
fn gate(extra: Option<Res<ExtraGames>>, mut script: Option<ResMut<ScriptState>>, mut sim: ResMut<SimState>, mut last: Local<Option<bool>>) {
    let on = extra_games::enabled(extra.as_deref());
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    if rt.game.extra_games != on {
        rt.game.extra_games = on;
        with_world(rt, &mut sim, |rt| {
            at::ensure(&mut rt.game);
        });
    }
    if *last != Some(on) {
        *last = Some(on);
        info!("arm wrestle: the extra co-op games are {}; the table is {}", if on { "on" } else { "off" }, if on { "made in the saloon" } else { "not made, and taken away where one was" });
    }
}

/// In the saloon: the table and chairs the game made, found (looked for again while not
/// there, and when the ones found are gone, as after loading a save). With the Extra co-op
/// games off none is found.
#[allow(clippy::too_many_arguments)]
fn look(
    mut sim: ResMut<SimState>,
    mut script: Option<ResMut<ScriptState>>,
    mut table: ResMut<ArmTable>,
    mut frames: Local<u32>,
    mut was: Local<Option<FormId>>,
    mut bodies: ResMut<ArmBodies>,
    extra: Option<Res<ExtraGames>>,
) {
    if !extra_games::enabled(extra.as_deref()) {
        if table.table.is_some() {
            *table = ArmTable::default();
        }
        if bodies.table.is_some() || bodies.stools.iter().any(Option::is_some) {
            bodies.table = None;
            bodies.stools = [None; 2];
        }
        return;
    }
    let Some(cell) = sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell) else { return };
    let here = |r: Option<FormId>| r.is_some_and(|r| sim.world.peek(r).is_some_and(|s| !s.deleted() && s.enabled()));
    let fresh = *was != Some(cell);
    *was = Some(cell);
    if !fresh && here(table.table) && table.stools.iter().all(|s| here(*s)) {
        return;
    }
    *frames = frames.wrapping_add(1);
    if !fresh && !frames.is_multiple_of(LOOK_EVERY) {
        return;
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    if !rt.game.data.name(cell).eq_ignore_ascii_case(CELL) {
        if table.table.is_some() {
            *table = ArmTable::default();
        }
        if bodies.table.is_some() {
            bodies.table = None;
            bodies.stools = [None; 2];
        }
        return;
    }
    let found = with_world(rt, &mut sim, |rt| at::find(&rt.game));
    let t = found.map_or_else(ArmTable::default, |t| ArmTable { table: Some(t.table), stools: t.stools.map(Some) });
    if t.table != table.table {
        info!(
            "arm wrestle: the table {}: table {:?}, chairs {:?}",
            if t.table.is_some() { "found" } else { "not there" },
            t.table.map(|r| format!("{:08X}", r.0)),
            t.stools.map(|s| s.map(|r| format!("{:08X}", r.0)))
        );
    }
    bodies.stools = t.stools.map(|s| s.map(|r| r.0));
    // The key matches go under in co-op: the saloon's cell, which this game found the table in.
    bodies.table = t.table.map(|_| cell.0);
    *table = t;
}

/// The compass heading (0 north, a quarter turn east: `crate::player::Player::heading`)
/// from `from` towards `to`. Sat down, the view looks across the table at the other side
/// [observed: in game: the guest's view looked along the table's edge, north, its opponent
/// out of view].
pub fn facing(from: [f32; 3], to: [f32; 3]) -> f32 {
    (to[0] - from[0]).atan2(to[1] - from[1])
}

/// Seated on one of the chairs: the card opens.
#[allow(clippy::too_many_arguments)]
fn open(
    table: Res<ArmTable>,
    seat: Res<PlayerSeat>,
    state: Res<State<PlayState>>,
    mut screen: ResMut<ArmScreen>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: ResMut<SimState>,
    mut was: Local<Option<u32>>,
    time: AidTime,
    mut arm: ResMut<ArmSeat>,
    mut player: ResMut<crate::player::Player>,
    bodies: Res<ArmBodies>,
) {
    let on = seat.on.filter(|_| seat.hold.is_some());
    // Sitting down during a menu is taken once play resumes: the preorder packs' message
    // boxes opened in the very frame the player sat, and the card never opened [design].
    if *state.get() != PlayState::Playing {
        return;
    }
    let fresh = on != *was;
    *was = on;
    let Some(stool) = on.filter(|_| fresh) else { return };
    let Some(i) = table.stool_index(stool) else { return };
    if screen.0.is_some() {
        return;
    }
    let Some(other) = table.stools[1 - i] else { return };
    let player_strength = script
        .as_mut()
        .and_then(|s| s.rt.as_mut())
        .map(|rt| with_world(rt, &mut sim, |rt| fnv_game::functions::actor_value(&mut rt.game, FormId::PLAYER_REF, fnv_game::actor_values::STRENGTH).unwrap_or(5.0)))
        .unwrap_or(5.0) as f32;
    info!("arm wrestle: seated on chair {i} ({stool:08X}), Strength {player_strength}");
    // The view turns across the table, at the other side's hands; the pitch stays.
    // From the seat itself: while getting on the body is still at the entry, to the side.
    let at = |r: FormId| sim.world.peek(r).map(|x| x.pos).or_else(|| sim.world.placed.get(r).map(|p| p.pos));
    if let (Some(from), Some(to)) = (at(FormId(stool)), table.table.and_then(at)) {
        player.heading = facing(from, to);
        info!("arm wrestle: the view turns to the table, heading {:.0} deg", player.heading.to_degrees());
    }
    screen.0 = Some(Arm {
        stool: FormId(stool),
        other,
        page: Page::Offer,
        bout: None,
        npc: None,
        foe: None,
        foe_name: String::new(),
        foe_strength: 5.0,
        foe_player: None,
        foe_state: Foe::Coming,
        foe_seated_at: None,
        // In co-op the chair's side: the match is the table's, not this player's.
        side: if arm.coop { i as u8 } else { 0 },
        player_strength,
        leaving: false,
        left_at: None,
        opened: time.elapsed_secs(),
    });
    if arm.coop {
        arm.at = bodies.table.map(|key| (key, i as u8, player_strength.round().clamp(1.0, 10.0) as u8));
        arm.asked_npc = false;
    }
}

/// On the card: whether the opponent is coming, seated or away.
fn watch_foe(time: AidTime, mut screen: ResMut<ArmScreen>, mut script: Option<ResMut<ScriptState>>, mut sim: ResMut<SimState>) {
    let Some(a) = screen.0.as_mut().filter(|a| a.page == Page::Offer && !a.leaving) else { return };
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    let other = a.other;
    let (state, strength, npc) = with_world(rt, &mut sim, |rt| {
        let g = &mut rt.game;
        // The Settler is found by editor ID (`at::opponent`); without him the card shows him away.
        let Some(npc) = at::opponent(g) else { return (foe(other, None, false, false), None, None) };
        let state = foe(other, at::called_to(g, npc), at::opponent_seated(g, npc), at::opponent_available(g).is_some());
        let strength = (state == Foe::Seated).then(|| at::opponent_strength(g, npc));
        (state, strength, Some(npc))
    });
    if a.foe_name.is_empty() {
        a.foe_name = npc.and_then(|n| sim.ref_name(Some(&rt.game), n.0)).map(std::borrow::Cow::into_owned).unwrap_or_else(|| tr("The Settler").into());
    }
    if state == a.foe_state && (state != Foe::Seated || a.foe.is_some()) {
        return;
    }
    info!("arm wrestle: opponent {} {state:?}", a.foe_name);
    a.foe_state = state;
    if let (Some(s), Some(npc)) = (strength, npc) {
        a.foe = Some(npc);
        a.foe_strength = s;
        a.foe_seated_at = Some(time.elapsed_secs());
    } else {
        a.foe = None;
        a.foe_seated_at = None;
    }
}

fn keys(input: ControlInput, time: AidTime, mut screen: ResMut<ArmScreen>, mut arm: ResMut<ArmSeat>, mut aid_taps: Local<u32>) {
    let Some(a) = screen.0.as_mut() else { return };
    let now = time.elapsed_secs();
    let test = test_aid();
    let test_taps = test.map(|t| t.0);
    let up = WALK_AWAY.into_iter().any(|c| input.just_pressed(c));
    let tap = input.just_pressed(TAP) || input.keys.just_pressed(KeyCode::Enter);
    if arm.coop {
        // The deciding game runs the bout: this screen sends what the player does. With a
        // player on the other chair the bout starts by itself; with the opponent seated
        // there, the start key asks for it.
        match a.page {
            Page::Offer | Page::Bout if up => a.leaving = true,
            Page::Offer => {
                let seated = a.foe_seated_at.filter(|_| a.foe.is_some());
                let start = tap || seated.is_some_and(|t| test.is_some_and(|aid| now - t >= aid.1));
                if seated.is_some() && start && !arm.asked_npc {
                    info!("arm wrestle: asks for the bout against {} (co-op)", a.foe_name);
                    arm.want_npc = true;
                    arm.asked_npc = true;
                }
            }
            Page::Bout => {
                if tap {
                    arm.taps += 1;
                }
                // The test aid taps steadily at its rate from the pull.
                match (test_taps, a.bout.as_ref().filter(|b| b.phase == Phase::Pull)) {
                    (Some(rate), Some(b)) => {
                        let due = ((now - b.started - fnv_game::armwrestle::COUNTDOWN).max(0.0) * rate) as u32;
                        while *aid_taps < due {
                            *aid_taps += 1;
                            arm.taps += 1;
                        }
                    }
                    _ => *aid_taps = 0,
                }
            }
            Page::Result => {}
        }
        return;
    }
    match a.page {
        Page::Offer => {
            if up {
                a.leaving = true;
                return;
            }
            // Only with him on the other chair.
            let Some(seated_at) = a.foe_seated_at.filter(|_| a.foe.is_some()) else { return };
            let start = tap || test.is_some_and(|t| now - seated_at >= t.1);
            if start {
                let bout_seed = seed(a.other.0, now);
                info!("arm wrestle: {} (Strength {}) against the player (Strength {}); the bout begins", a.foe_name, a.foe_strength, a.player_strength);
                a.bout = Some(Bout::new([a.player_strength, a.foe_strength], now));
                a.npc = Some(NpcTapper::new(a.foe_strength, now + fnv_game::armwrestle::COUNTDOWN, bout_seed));
                a.page = Page::Bout;
            }
        }
        Page::Bout => {
            let Some(b) = a.bout.as_mut() else { return };
            if up {
                // Getting up mid-bout gives it up.
                info!("arm wrestle: left mid-bout; the opponent wins");
                b.winner = Some(1 - a.side);
                b.phase = Phase::Done;
                b.ended = Some(now);
                return;
            }
            if tap {
                b.tap(a.side, now);
            }
            if let Some(rate) = test_taps {
                // The test aid taps steadily at its rate.
                let pull = b.started + fnv_game::armwrestle::COUNTDOWN;
                let due = ((now - pull).max(0.0) * rate) as u32;
                while b.phase == Phase::Pull && b.taps[a.side as usize] < due {
                    b.tap(a.side, now);
                }
            }
        }
        Page::Result => {}
    }
}

/// `NVF_PLAY_TEST_ARMWRESTLE=<taps a second>[:<seconds>]`: start a bout that long after
/// the opponent sits (0 by default) and tap at that rate. A test aid for the smoke
/// scenario; not a game behaviour.
fn test_aid() -> Option<(f32, f32)> {
    let v = std::env::var("NVF_PLAY_TEST_ARMWRESTLE").ok()?;
    parse_aid(&v)
}

fn parse_aid(v: &str) -> Option<(f32, f32)> {
    let mut it = v.trim().split(':');
    let rate = it.next()?.trim().parse().ok()?;
    let after = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0);
    Some((rate, after))
}

fn step(time: AidTime, mut screen: ResMut<ArmScreen>, mut flourish: MessageWriter<crate::flourish::Flourish>, arm: Res<ArmSeat>, tables: Option<Res<Tables>>, sim: Res<SimState>) {
    let Some(a) = screen.0.as_mut() else { return };
    let now = time.elapsed_secs();
    if arm.coop {
        // The match the deciding game sends, while this player wrestles in it.
        let me = tables.as_deref().and_then(|t| t.me).unwrap_or(crate::armwrestle_coop::HOST);
        if let (Some((_, b, who)), Some(side)) = (arm.bout.as_ref(), arm.my_side(me)) {
            a.side = side;
            a.npc = None;
            a.foe_name = match who[1 - side as usize] {
                Wrestler::Player(p) => tables.as_deref().map_or_else(|| trf("Player {n}", &[("n", &p)]), |t| t.name(p)),
                Wrestler::Npc(r) => sim.ref_name(None, r).map(std::borrow::Cow::into_owned).filter(|n| !n.is_empty()).unwrap_or_else(|| a.foe_name.clone()),
            };
            a.foe_strength = b.strength[1 - side as usize];
            a.foe_player = match who[1 - side as usize] {
                Wrestler::Player(p) => Some(p),
                Wrestler::Npc(_) => None,
            };
            if a.page == Page::Offer && b.phase != Phase::Done {
                info!("arm wrestle: the bout begins against {} (co-op, side {side})", a.foe_name);
                a.page = Page::Bout;
            }
            if a.page != Page::Offer {
                a.bout = Some(b.clone());
            }
        }
    }
    let Some(b) = a.bout.as_mut() else { return };
    if !arm.coop {
        b.step(now);
        if let Some(npc) = a.npc.as_mut() {
            npc.drive(b, 1 - a.side, now);
        }
    }
    if a.page == Page::Bout && b.phase == Phase::Done {
        a.page = Page::Result;
        let won = b.winner == Some(a.side);
        info!("arm wrestle: {} after {:.1}s, taps {:?}, meter {:.2}", if won { "won" } else { "lost" }, b.ended.unwrap_or(now) - b.started - fnv_game::armwrestle::COUNTDOWN, b.taps, b.meter);
        if won {
            flourish.write(crate::flourish::Flourish { kind: crate::flourish::Highlight::ArmWrestle, text: tr("YOU WIN").into() });
        }
    }
    // Against another player both get up on the winner's schedule, the highlight's
    // length on: the loser's screen has no highlight, and alone it got up 2.4 s before the
    // winner, its puppet walking off while the winner still sat [observed: two-player
    // test run: the guest up 2.6 s after the loss, the host 5.0 s].
    let board = board_after(a.foe_player.is_some() || b.winner == Some(a.side));
    if a.page == Page::Result && !a.leaving && b.ended.is_some_and(|e| now - e >= board + RESULT_HOLD) {
        a.leaving = true;
    }
}

/// The match view's pitch: down onto the clasp, the opponent's face in the upper part of
/// the screen over the shoulder [design].
pub const MATCH_PITCH: f32 = -0.61;

/// How long a match waits for the player to be on the seat before it aims anyway
/// (seconds) [design].
const AIM_WAIT: f32 = 4.0;

/// Whether the player is on `stool` (GetSitting 3 there), not still getting on: aimed
/// while getting on, from the side entry, the camera's line was off the table [design].
pub fn seated_on(using: Option<fnv_game::game::FurnitureUse>, stool: FormId) -> bool {
    using.is_some_and(|u| u.reference == stool && u.state == fnv_actor::furniture::state::ON)
}

/// The match's view: seated at the table the camera goes to third person, over the
/// shoulder, where the player's own body wrestles (its arms posed to the clasp, nvforever
/// `armwrestle_arm`; the first-person arms are not), and turns once to look across the table
/// down onto the clasped hands, the opponent above them; the mouse looks around after. Up again,
/// the view it had comes back. While the match runs nvforever's `armwrestle_view` holds the
/// camera close over the shoulder [observed: in game: in first person the table filled the
/// screen, the opponent cut off at the chest, the player's own arm not there].
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn match_camera(
    time: AidTime,
    screen: Res<ArmScreen>,
    table: Res<ArmTable>,
    sim: Res<SimState>,
    mut control: ResMut<crate::control::PlayerControl>,
    mut player: ResMut<crate::player::Player>,
    mut st: Local<Option<(FormId, crate::control::Pov, Option<f32>)>>,
    script: Option<Res<ScriptState>>,
    end: Res<ArmEndHold>,
) {
    use crate::control::Pov;
    let now = time.elapsed_secs();
    let active = screen.0.as_ref().map(|a| (a.stool, a.left_at.is_none()));
    match (active, st.as_mut()) {
        (Some((stool, true)), None) => {
            info!("arm wrestle: the match's view: third person (was {:?})", control.pov);
            *st = Some((stool, control.pov, Some(now)));
            control.pov = Pov::Third;
        }
        (Some((stool, true)), Some((_, _, since))) => {
            let Some(started) = *since else { return };
            let at = |r: FormId| sim.world.peek(r).map(|x| x.pos).or_else(|| sim.world.placed.get(r).map(|p| p.pos));
            let using = script.as_deref().and_then(|s| s.rt.as_ref()).and_then(|rt| rt.game.furniture_use(FormId::PLAYER_REF));
            if !seated_on(using, stool) && now - started < AIM_WAIT {
                return;
            }
            // Straight across the table from the seat, looking down onto the clasp: the
            // camera over the shoulder behind (its pivot is not the seated body's).
            if let (Some(seat), Some(t)) = (at(stool), table.table.and_then(at)) {
                player.heading = facing(seat, t);
                player.pitch = MATCH_PITCH;
                info!("arm wrestle: the view looks across the table, heading {:.0} pitch {:.0} deg", player.heading.to_degrees(), player.pitch.to_degrees());
            }
            *since = None;
        }
        // Getting up from the chair: keep third person until the screen closes (and the
        // end view, if a bout settled, has finished).
        (Some((_, false)), Some(_)) => {}
        // The end view has the third-person view still.
        (None, Some(_)) if end.0 => {}
        (None, Some((_, was, _))) => {
            if *was != Pov::Third && control.pov == Pov::Third {
                control.pov = *was;
            }
            info!("arm wrestle: the match's view ends ({:?} again)", control.pov);
            *st = None;
        }
        (Some((_, false)), None) | (None, None) => {}
    }
}

/// Getting up: the screen closes and the player stands (the furniture). The game lets the
/// opponent go once nobody sits across from him (`armwrestle_table::tick`).
#[allow(clippy::too_many_arguments)]
fn leave(
    time: AidTime,
    table: Res<ArmTable>,
    mut screen: ResMut<ArmScreen>,
    mut seat: ResMut<PlayerSeat>,
    mut ended: MessageWriter<ArmEnded>,
    mut end: ResMut<ArmEndHold>,
    mut arm: ResMut<ArmSeat>,
    extra: Option<Res<ExtraGames>>,
) {
    let now = time.elapsed_secs();
    // The Extra co-op games went off with the player at the table: up.
    if !extra_games::enabled(extra.as_deref()) {
        if let Some(a) = screen.0.as_mut().filter(|a| !a.leaving) {
            info!("arm wrestle: the extra co-op games went off; getting up");
            a.leaving = true;
        }
    }
    // On one of the table's chairs and not getting up: the keys are this game's, Jump its
    // tap and a step away the way up (`PlayerSeat::game`; the card may not be open yet,
    // waiting for a message box to close): there Space was Jump and stood the player up.
    let staying = screen.0.as_ref().is_none_or(|a| !a.leaving && a.left_at.is_none());
    let want = staying && seat.hold.is_some() && seat.on.is_some_and(|s| table.stool_index(s).is_some());
    if seat.game != want {
        seat.game = want;
    }
    let Some(a) = screen.0.as_mut() else { return };
    // Up some other way (the chair left by moving): as leaving.
    if (a.leaving || seat.hold.is_none()) && a.left_at.is_none() {
        a.leaving = true;
        a.left_at = Some(now);
        seat.leave = seat.hold.is_some();
        info!("arm wrestle: getting up");
        arm.at = None;
        arm.asked_npc = false;
    }
    // Up: the screen is done; a settled bout gets its end view.
    if a.left_at.is_some() && seat.hold.is_none() {
        if let Some(won) = a.won() {
            ended.write(ArmEnded { table: table.table.map_or(a.stool.0, |t| t.0), won, opponent: a.foe.map(|r| r.0), peer: a.foe_player });
            // Hold third person immediately so `match_camera` (chained right after this)
            // does not restore first person before `armwrestle_end::begin` runs next frame.
            end.0 = true;
        }
        info!("arm wrestle: up; closed");
        screen.0 = None;
    }
}

/// The meter's track, interface units.
const METER_W: f32 = 420.0;
const METER_H: f32 = 14.0;
/// The tap prompt's place: the view's lower third, under the clasped hands the match camera
/// centres (nvforever `armwrestle_view`), above the HUD's bars (their tops at about 800 of
/// the 960 units) [design].
const PROMPT_TOP: f32 = 680.0;

/// A control's key as the card names it, without the brackets the prompt puts round it.
fn key_of(bindings: Option<&Bindings>, c: Control) -> String {
    bindings.map_or_else(|| "?".to_string(), |b| b.prompt(c).trim_matches(['[', ']']).to_string())
}

fn draw(mut commands: Commands, screen: Res<ArmScreen>, time: AidTime, casino: Option<Res<CasinoFaces>>, bindings: Option<Res<Bindings>>, old: Query<Entity, With<ArmRoot>>, mut arm: ResMut<ArmSeat>) {
    for e in &old {
        commands.entity(e).despawn();
    }
    let hud = screen.0.as_ref().is_some_and(|a| a.page != Page::Offer);
    if arm.hud != hud {
        arm.hud = hud;
    }
    let Some(a) = screen.0.as_ref() else { return };
    let now = time.elapsed_secs();
    let plain;
    let f = match casino.as_deref() {
        Some(f) => f,
        None => {
            plain = CasinoFaces::plain();
            &plain
        }
    };
    let tap_key = key_of(bindings.as_deref(), TAP);
    let root = commands.spawn((ArmRoot, Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(25), Pickable::IGNORE)).id();
    commands.entity(root).with_children(|p| match a.page {
        Page::Offer => {
            let who = if a.foe_name.is_empty() { tr("The Settler") } else { a.foe_name.as_str() };
            let (status, first) = match a.foe_state {
                Foe::Seated => (trf("{who} is ready.", &[("who", &who)]), row(&tap_key, tr("Start the bout"))),
                Foe::Coming => (trf("{who} is coming over...", &[("who", &who)]), row(&tap_key, tr("Wait")).enabled(false)),
                Foe::Away => (tr("Nobody is free to wrestle right now.").to_string(), row(&tap_key, tr("Wait")).enabled(false)),
            };
            let rows = [first, row(&key_of(bindings.as_deref(), LEAVE), tr("Get up"))];
            let foot = trf("Tap {key} as fast as you can to force the arm down. Strength helps a little.", &[("key", &tap_key)]);
            crate::casino_hud::menu_card(p, f, CardText { title: tr("Arm Wrestling"), sub: &status, rows: &rows, foot: &foot });
        }
        Page::Bout | Page::Result => {
            let Some(b) = a.bout.as_ref() else { return };
            let me = a.side as usize;
            let rows = [
                crate::casino_hud::ScoreRow { name: tr("You").into(), score: format!("{}", b.taps[me]), note: trf("STR {n}", &[("n", &(a.player_strength as i32))]), up: true },
                crate::casino_hud::ScoreRow { name: a.foe_name.clone(), score: format!("{}", b.taps[1 - me]), note: trf("STR {n}", &[("n", &(b.strength[1 - me] as i32))]), up: false },
            ];
            let won = a.won() == Some(true);
            let board = a.page == Page::Result && b.ended.is_some_and(|e| now - e >= board_after(won));
            // The taps until the leaderboard, which takes their place (both up at once looked wrong) [design].
            if !board {
                crate::casino_hud::score_panel(p, f, &rows, Some(tr("Taps")));
            }
            if a.page == Page::Result {
                // The YOU WIN highlight alone first, then the leaderboard.
                if !board {
                    return;
                }
                let winner = if won { tr("You").to_string() } else { a.foe_name.clone() };
                let loser = if won { a.foe_name.clone() } else { tr("You").to_string() };
                let places = [crate::casino_hud::Place { name: winner.clone(), detail: tr("Arm down").into() }, crate::casino_hud::Place { name: loser, detail: String::new() }];
                crate::casino_hud::leaderboard(p, f, &winner, &places);
            } else {
                let left = b.countdown_left(now);
                let prompt = if left > 0.0 { format!("{}", left.ceil() as i32) } else { trf("TAP {key}", &[("key", &tap_key.to_uppercase())]) };
                prompt_and_meter(p, f, &prompt, b.lean(a.side));
            }
        }
    });
}

/// The one centred prompt, and the meter under it: the marker right of the middle is
/// this player winning.
fn prompt_and_meter(p: &mut ChildSpawnerCommands, f: &CasinoFaces, prompt: &str, lean: f32) {
    use crate::interface::{amber, u};
    let w = crate::casino_hud::width(f, 2, prompt);
    let box_w = METER_W.max(w) + 60.0;
    p.spawn(Node { position_type: PositionType::Absolute, left: Val::Percent(50.0), margin: UiRect::left(u(-box_w / 2.0)), top: u(PROMPT_TOP), width: u(box_w), height: u(110.0), ..default() }).with_children(|b| {
        crate::casino_hud::glass(b, 0.0, 0.0, box_w, 104.0);
        crate::casino_hud::line(b, f, 2, prompt, (box_w - w) / 2.0, 46.0, amber(255.0));
        let x0 = (box_w - METER_W) / 2.0;
        let y = 70.0;
        b.spawn((Node { position_type: PositionType::Absolute, left: u(x0), top: u(y), width: u(METER_W), height: u(METER_H), ..default() }, BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)), Outline { width: u(1.0), offset: u(0.0), color: amber(200.0) }));
        // This player's share of the track, from the left.
        let share = ((lean + 1.0) / 2.0).clamp(0.0, 1.0);
        b.spawn((Node { position_type: PositionType::Absolute, left: u(x0), top: u(y), width: u(METER_W * share), height: u(METER_H), ..default() }, BackgroundColor(amber(200.0).with_alpha(0.75))));
        b.spawn((Node { position_type: PositionType::Absolute, left: u(x0 + METER_W / 2.0 - 1.0), top: u(y - 4.0), width: u(2.0), height: u(METER_H + 8.0), ..default() }, BackgroundColor(amber(255.0))));
    });
}

#[cfg(test)]
mod facing_tests {
    use super::facing;
    use std::f32::consts::FRAC_PI_2;

    /// The camera aims once the player is on the seat, not while getting on.
    #[test]
    fn the_view_waits_for_the_seat() {
        use fnv_game::game::FurnitureUse;
        use fnv_sim::FormId;
        let stool = FormId(0xFF7F_A001);
        let using = |reference, state| Some(FurnitureUse { reference, marker_id: 12, state });
        assert!(!super::seated_on(None, stool));
        assert!(!super::seated_on(using(stool, 2), stool), "getting on");
        assert!(!super::seated_on(using(FormId(0xFF7F_A002), 3), stool), "the other seat");
        assert!(super::seated_on(using(stool, 3), stool));
    }

    /// From the east seat the view faces west across the table, from the west seat east;
    /// a table to the north is straight ahead.
    #[test]
    fn seated_view_faces_the_table() {
        let table = [350.0, 300.0, 3456.0];
        assert!((facing([392.0, 300.0, 3482.0], table) + FRAC_PI_2).abs() < 1e-5);
        assert!((facing([308.0, 300.0, 3482.0], table) - FRAC_PI_2).abs() < 1e-5);
        assert!(facing([350.0, 250.0, 3482.0], table).abs() < 1e-5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_waits_for_the_opponent_on_the_other_chair() {
        let (other, elsewhere) = (FormId(0xFF00_0002), FormId(0x0010_6192));
        assert_eq!(foe(other, Some(other), true, true), Foe::Seated);
        assert_eq!(foe(other, Some(other), false, true), Foe::Coming);
        // Not called yet: coming while he is about, else nobody.
        assert_eq!(foe(other, None, false, true), Foe::Coming);
        assert_eq!(foe(other, None, false, false), Foe::Away);
        // Sent to another seat is not ours.
        assert_eq!(foe(other, Some(elsewhere), true, true), Foe::Away);
    }

    #[test]
    fn the_leaderboard_waits_for_the_highlight_after_a_win_only() {
        assert_eq!(board_after(false), 0.0);
        assert_eq!(board_after(true), crate::flourish::LIFE);
    }

    #[test]
    fn the_test_aid_reads_a_rate_and_a_wait() {
        assert_eq!(parse_aid("8"), Some((8.0, 0.0)));
        assert_eq!(parse_aid(" 7.5 : 2 "), Some((7.5, 2.0)));
        assert_eq!(parse_aid("fast"), None);
    }

    /// The tap is not a way up, and every movement key but it is.
    #[test]
    fn jump_taps_and_a_step_away_gets_up() {
        assert!(!WALK_AWAY.contains(&TAP));
        assert!(WALK_AWAY.contains(&LEAVE));
        assert_eq!(WALK_AWAY.len(), 4);
    }

    /// The chair's keys name themselves without the prompt's brackets.
    #[test]
    fn a_control_is_named_without_brackets() {
        assert_eq!(key_of(None, TAP), "?");
        let b = Bindings::game_defaults();
        let name = key_of(Some(&b), TAP);
        assert!(!name.contains('[') && !name.contains(']') && !name.is_empty(), "{name}");
    }

    fn camera_test_app(settled: bool) -> App {
        let stool = FormId(0xFF7F_A001);
        let other = FormId(0xFF7F_A002);
        let mut extra = ExtraGames::default();
        extra.set_own(true);
        let bout = settled.then_some(Bout {
            phase: Phase::Done,
            started: 0.0,
            meter: 1.0,
            taps: [20, 10],
            strength: [5.0, 5.0],
            winner: Some(0),
            ended: Some(5.0),
        });
        let arm = Arm {
            stool,
            other,
            page: if settled { Page::Result } else { Page::Offer },
            bout,
            npc: None,
            foe: Some(FormId(0x0010_4F08)),
            foe_name: "Opponent".into(),
            foe_strength: 5.0,
            foe_player: None,
            foe_state: Foe::Seated,
            foe_seated_at: Some(1.0),
            side: 0,
            player_strength: 5.0,
            leaving: false,
            left_at: None,
            opened: 0.0,
        };
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<crate::pause::PlayClock>()
            .insert_resource(extra)
            .insert_resource(ArmTable { table: Some(FormId(0xFF7F_A000)), stools: [Some(stool), Some(other)] })
            .insert_resource(SimState::over_placed([]))
            .insert_resource(ArmScreen(Some(arm)))
            .init_resource::<ArmEndHold>()
            .init_resource::<ArmSeat>()
            .insert_resource(PlayerSeat { hold: Some([315.0, 338.0, 3482.0]), on: Some(stool.0), seated: true, ..default() })
            .insert_resource(crate::control::PlayerControl::default())
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 120.0, feet: [315.0, 338.0, 3482.0], body_eye: None, body_view: None, placed: None })
            .add_message::<ArmEnded>()
            .add_systems(Update, (leave, match_camera).chain());
        app
    }

    #[test]
    fn match_camera_keeps_third_person_through_getting_up_and_end_hold() {
        use crate::control::{PlayerControl, Pov};
        let mut app = camera_test_app(true);
        // Seated: switches from first person to third person.
        app.update();
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);
        assert!(!app.world().resource::<ArmEndHold>().0);

        // Getting up starts (`left_at` set while still on the chair): must stay in third person.
        app.world_mut().resource_mut::<ArmScreen>().0.as_mut().unwrap().leaving = true;
        app.update();
        assert!(app.world().resource::<ArmScreen>().0.as_ref().unwrap().left_at.is_some());
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third, "must not drop to first person while getting off the chair");
        assert!(app.world().resource::<PlayerControl>().third_person_view());

        // Finished standing up: `leave` sets `ArmEndHold(true)` before `match_camera` runs in
        // the same frame, so third person stays active across the hand-off to `armwrestle_end`.
        app.world_mut().resource_mut::<PlayerSeat>().hold = None;
        app.update();
        assert!(app.world().resource::<ArmScreen>().0.is_none());
        assert!(app.world().resource::<ArmEndHold>().0);
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third, "must hold third person on the hand-off frame");
        assert!(app.world().resource::<PlayerControl>().third_person_view());

        // End view finishes and releases `ArmEndHold`: pre-match first-person POV comes back.
        app.world_mut().resource_mut::<ArmEndHold>().0 = false;
        app.update();
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
    }

    #[test]
    fn leaving_before_bout_settles_restores_first_person_without_end_hold() {
        use crate::control::{PlayerControl, Pov};
        let mut app = camera_test_app(false);
        app.update();
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);

        app.world_mut().resource_mut::<ArmScreen>().0.as_mut().unwrap().leaving = true;
        app.update();
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::Third);

        app.world_mut().resource_mut::<PlayerSeat>().hold = None;
        app.update();
        assert!(app.world().resource::<ArmScreen>().0.is_none());
        assert!(!app.world().resource::<ArmEndHold>().0);
        assert_eq!(app.world().resource::<PlayerControl>().pov, Pov::First);
    }
}
