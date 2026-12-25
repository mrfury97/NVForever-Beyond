//! The drinking contest in the world (NVForever's own mini-game [design]): the bottle on
//! the bar counter, where the drinkers stand, their passing out and the winner's dance. The
//! prop is `fnv_game::drink_table`; the contest and its screen are `crate::drink_contest`;
//! the stake page and co-op are `crate::drink_coop`.
//!
//! - **Only with the Extra co-op games on** [design]: [`props`] keeps `Game::extra_games` as
//!   the row says and makes, enables or disables the prop when the row changes or the
//!   saloon's cell loads; a bottle used with them off starts nothing.
//! - **Activation**: E on the bottle ("Drink Whiskey", `crate::activate`, never picked
//!   up) sends [`BottleUsed`]; here it becomes `drink_coop`'s `DrinkActivate`, which opens
//!   the stake page and, once the contest is agreed, sends `DrinkStart` on every machine.
//! - **The marks**: on `DrinkStart` for one of the bottles, this player (when a drinker)
//!   steps onto the mark of its slot (`fnv_game::drink_table::mark`), facing the counter,
//!   the weapon away, and the view goes outside (third person), so the body and its
//!   drinks are seen [design]. Another player's body is put on its mark by its own game
//!   and comes here as its puppet does.
//! - **The contest camera**: while this player drinks, the view is one fixed camera across
//!   the counter from the marks, looking at the drinkers' centre, so every drinker is seen
//!   from the front ([`DrinkWorld::shot`], `fnv_game::drink_table::contest_shot`, pulled in
//!   by a ray as the win shot is; drawn by nvforever `drink_stage`) until the win shot or
//!   the contest's end [design: the game camera is not on
//!   the drinkers' backs but faces them, so everyone drinking is seen].
//! - **A drink at each shrink**: this player's `Shrink` sends [`ContestDrink`] (the whiskey,
//!   on the body only: nothing used up and no effect). [stub: this tree has no consume
//!   animation for a body to play it, so nothing reads the message yet.]
//! - **Passing out**: this player's `PassedOut` lays the body down where it stands as a
//!   knockdown does (`fnv_game::Game::knock_down`, nvforever `player_knockdown`: the
//!   ragdoll, the controls held), tipped backwards away from the counter, and holds it down
//!   (`RefExtra::unconscious`, as SetUnconscious holds a lying actor) until the contest
//!   is over. The others see the puppet fall by co-op's own rule for a player lying in
//!   its own game.
//! - **The winner dances** ([`WIN_DANCE`], the tap dance) from its `Winner` until the
//!   contest's end, then stands as before. A drink still playing ends first
//!   ([`ContestDrinkStop`]), so the dance is not under its last seconds. A player who wins
//!   steps off its mark onto the bar's stage (`fnv_game::drink_table::stage`: open floor
//!   in front of the counter, facing the camera) and dances there; its puppet goes there on the
//!   others' screens as it goes anywhere.
//! - **The win shot**: when a player wins, every drinker at the table (standing, or lying
//!   passed out) sees the dance through the stage's one camera, on the room's side of the
//!   winner with the counter behind it, above the head and looking down at it, with a soft fill light by the
//!   camera faded up on the winner's front ([`DrinkWorld::stage`], drawn by nvforever
//!   `drink_stage`), until the contest's end [design: from behind,
//!   the dance read as a lean on the counter; from the front against the bright windows the
//!   winner was a silhouette. One fixed shot shows the same lit frame on every screen].
//!   The camera is pulled in to the first thing between it and the winner (a ray). It
//!   stands back and high enough that the winner's head is under the contest screen's
//!   banner and board (the top third). The shot and the dance hold until the winner's own
//!   contest screen closes ([`stage_seconds`]), on every screen alike: a loser's screen,
//!   which closes sooner, keeps the shot until then.
//! - **Waking up**: when the contest ends (`DrinkEnded`, or its screen gone), the hold
//!   is let go: the body gets up by the game's get-up clip (`GetUpFaceUp` /
//!   `GetUpFaceDown`), the view and the controls come back with it, and the view the
//!   player had before the contest is put back once they stand.
//!
//! Test aid `NVF_PLAY_TEST_DRINK_TABLE=<seconds>:<seed>[:<skill>[:<NPCs>]]`: that long
//! after the start (world aid seconds), a contest at the first bar's bottle with this
//! player, its steering held to the centre this well (0..[`MAX_AID_SKILL`],
//! `DrinkLink::aid_skill`: 1 is the aid's usual pull, more pulls harder; 0 drifts out and
//! passes out), against the nearest NPCs of the loaded cells where they
//! stand (none by default; alone the contest runs until this player passes out, with
//! NPCs it has a winner). A test aid; not a game behaviour.
//!
//! Log lines start `drink world:`.

use crate::control::{PlayerControl, Pov};
use crate::extra_games::{self, ExtraGames};
use crate::drink_contest::{DrinkEnded, DrinkEvent, DrinkLink, DrinkScreen, DrinkStart};
use crate::phys::PhysState;
use crate::player::Player;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::{PlaySet, PlayState};
use bevy::prelude::*;
use fnv_game::drink_contest::{Event, Who};
use fnv_game::drink_table::{self as dt, Bar};
use fnv_phys::{layers, Filter};
use fnv_sim::FormId;
use fnv_util::words::tr;

/// E on a drinking contest's bottle (`crate::activate`).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BottleUsed {
    pub bottle: u32,
}

/// This player takes a drink of `item` in the contest: the body plays the drink of that
/// item used from the inventory, nothing is used up (no clip plays it yet).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContestDrink {
    pub item: u32,
}

/// This player's contest drink still playing ends now: the
/// winner's dance starts at once instead of under the end of the last drink.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContestDrinkStop;

/// The test aid's strongest steering ([`NVF_PLAY_TEST_DRINK_TABLE`](self)'s skill): 1 is
/// the screen's bot pull, which loses to some seeds against a strong drinker; up to this
/// much more, for a run that has to win (the tap dance's).
pub const MAX_AID_SKILL: f32 = 4.0;

/// The speed a passing-out body is tipped away from the table with (game units a
/// second): it falls where it stands, not onto the table [design: a slump, far under a
/// push's 300 a point of force, `fnv_game::unconscious::PUSH_SPEED`].
pub const TIP_SPEED: f32 = 70.0;
/// ... and upwards [design: none, it drops].
pub const TIP_RISE: f32 = 0.0;
/// The winner's dance, by its emote key (`crate::emotes::CATALOG`): the tap dance
/// [design: a tap dance or something silly, not the
/// cheer; observed: `fnvtool esm decode --edid SpecialIdleNVTapDance`, the IDLE record,
/// `SpecialIdle_NVTapDance.kf`, danced in place]. Played as the emote, so the others
/// see it on this player's puppet through the emotes' co-op channel.
pub const WIN_DANCE: &str = "tap-dance";

/// This player at a contest's table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtTable {
    pub bottle: u32,
    pub bar: &'static Bar,
    pub slot: usize,
    /// The view before the contest, put back once the player stands again.
    pub pov: Pov,
    /// Passed out and held down.
    pub held: bool,
    /// The contest is over: waiting for the player to be up to give the view back.
    pub over: bool,
    /// Won: dancing until the contest's end.
    pub dancing: bool,
    /// The contest's slots that are players (bit `i` for slot `i`): a player's win is
    /// danced on the stage.
    pub players: u8,
}

/// The win shot while a player's win is danced: the camera every drinker at the table
/// sees through, the point it looks at and the fill light's place (nvforever
/// `drink_stage`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageView {
    pub camera: [f32; 3],
    pub look_at: [f32; 3],
    pub light: [f32; 3],
}

/// The contest this player drinks in, if any.
#[derive(Resource, Default, Debug)]
pub struct DrinkWorld {
    pub at: Option<AtTable>,
    /// The win shot, from a player's `Winner` until [`DrinkWorld::stage_until`].
    pub stage: Option<StageView>,
    /// The contest shot while this player drinks: across the counter at the drinkers'
    /// fronts ([`contest_view`]; its `light` is unused). The win shot goes over it.
    pub shot: Option<StageView>,
    /// When the win shot lets go (the app's elapsed seconds): the winner's own contest
    /// screen's close, the same on every screen ([`stage_seconds`]).
    pub stage_until: f32,
    /// Counts for the exit line: contests joined, drinks, pass-outs, wake-ups.
    pub joined: u32,
    pub drinks: u32,
    pub passed_out: u32,
    pub woke: u32,
    pub dances: u32,
}

pub struct DrinkWorldPlugin;

impl Plugin for DrinkWorldPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<BottleUsed>()
            .add_message::<ContestDrink>()
            .add_message::<ContestDrinkStop>()
            .init_resource::<DrinkWorld>()
            // After the menus, where the contest's screen writes the events and the end this reads,
            // so after the scripts too (#7899).
            .add_systems(Update, (props, test_aid, activated, started, events, ended).chain().after(PlaySet::Ui))
            .add_systems(Last, report);
    }
}

/// Where the tip sends a body standing on a mark facing `heading` (the counter): straight
/// backwards, flat.
pub fn tip(heading: f32) -> [f32; 3] {
    // Heading h faces (sin h, cos h).
    let (s, c) = heading.sin_cos();
    [-s * TIP_SPEED, -c * TIP_SPEED, TIP_RISE]
}

/// How far short of what it hits the win camera is pulled in, and where the fill light
/// hangs: this far from the point the camera looks at, towards the camera, and this much
/// above that line (game units) [design: the light as near the dancer as before the
/// camera stood back].
pub const STAGE_CLEAR: f32 = 8.0;
pub const STAGE_LIGHT_OUT: f32 = 110.0;
pub const STAGE_LIGHT_UP: f32 = 30.0;

/// The engine lock held with the win shot, locking no control: the corner and quest
/// messages stay held while it is up (`crate::corner_messages::in_world_game`, as during
/// the contest's screen), so a loser's held messages do not come back over the dance
/// [design: the compass hint over a loser's held shot].
pub const STAGE_LOCK_KEY: &str = "nvforever:drink_stage";

/// How long the win shot holds after the `Winner`: until the winner's contest screen
/// closes (its highlight, then its leaderboard's hold), on every screen, so the
/// losers' screens, which close sooner, let go of it with the winner's [design: both
/// screens close together].
pub fn stage_seconds() -> f32 {
    crate::drink_contest::board_after(true) + crate::drink_contest::RESULT_HOLD
}

/// The win shot of `bar`: its stage camera, pulled in to the first thing between it and
/// the point it looks at (`phys`, when there is one), never nearer than 40% of the way.
pub fn stage_view(bar: &Bar, phys: Option<&mut PhysState>) -> StageView {
    let st = dt::stage(bar);
    let (dir, reach) = pulled_in(st.camera, st.look_at, phys);
    let camera = [st.look_at[0] + dir[0] * reach, st.look_at[1] + dir[1] * reach, st.look_at[2] + dir[2] * reach];
    let out = reach.min(STAGE_LIGHT_OUT);
    let light = [st.look_at[0] + dir[0] * out, st.look_at[1] + dir[1] * out, st.look_at[2] + dir[2] * out + STAGE_LIGHT_UP];
    StageView { camera, look_at: st.look_at, light }
}

/// The contest shot of `bar` with `drinkers` at its marks: its contest camera across the
/// counter (`fnv_game::drink_table::contest_shot`), pulled in as the win shot is.
pub fn contest_view(bar: &Bar, drinkers: usize, phys: Option<&mut PhysState>) -> StageView {
    let (want, look_at) = dt::contest_shot(bar, drinkers);
    let (dir, reach) = pulled_in(want, look_at, phys);
    let camera = [look_at[0] + dir[0] * reach, look_at[1] + dir[1] * reach, look_at[2] + dir[2] * reach];
    StageView { camera, look_at, light: camera }
}

/// What blocks the win camera: everything but the layers characters pass through and
/// actors' hit volumes.
fn filter() -> Filter {
    Filter { exclude_layers: layers::object_ignores().union(layers::actor_volumes()), ..Default::default() }
}

/// From `look_at` towards `camera`: the direction and how far out the camera may stand,
/// short of the first thing in between (`phys`, when there is one), never nearer than 40%
/// of the way.
fn pulled_in(camera: [f32; 3], look_at: [f32; 3], phys: Option<&mut PhysState>) -> ([f32; 3], f32) {
    let d = [camera[0] - look_at[0], camera[1] - look_at[1], camera[2] - look_at[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
    let dir = [d[0] / len, d[1] / len, d[2] / len];
    let reach = phys.and_then(|p| p.ray(look_at, dir, len, filter())).map_or(len, |h| (h.distance - STAGE_CLEAR).max(len * 0.4));
    (dir, reach)
}

/// E on a bottle: the stake page (`drink_coop`).
fn activated(mut used: MessageReader<BottleUsed>, mut out: MessageWriter<crate::drink_coop::DrinkActivate>, world: Res<DrinkWorld>, extra: Option<Res<ExtraGames>>) {
    for u in used.read() {
        if !extra_games::enabled(extra.as_deref()) {
            info!("drink world: bottle {:08X}: the extra co-op games are off", u.bottle);
            continue;
        }
        if world.at.is_some() {
            info!("drink world: bottle {:08X}: already at a contest", u.bottle);
            continue;
        }
        let key = dt::bar_of_bottle(FormId(u.bottle)).map_or("?", |b| b.key);
        info!("drink world: bottle {:08X} ({key}) activated: the stake page", u.bottle);
        out.write(crate::drink_coop::DrinkActivate { bottle: u.bottle });
    }
}

/// A contest starts at one of the bottles: this player (a drinker) steps onto its mark.
fn started(
    mut starts: MessageReader<DrinkStart>,
    link: Res<DrinkLink>,
    mut world: ResMut<DrinkWorld>,
    mut phys: Option<ResMut<PhysState>>,
    mut player: ResMut<Player>,
    mut control: ResMut<PlayerControl>,
    extra: Option<Res<ExtraGames>>,
) {
    for s in starts.read() {
        if !extra_games::enabled(extra.as_deref()) {
            continue;
        }
        let Some(bar) = dt::bar_of_bottle(FormId(s.bottle)) else { continue };
        // This player's slot: the co-op link's, else (alone) the first player's.
        let slot = if link.on { link.local } else { s.drinkers.iter().position(|d| matches!(d.who, Who::Player(_))) };
        let Some(slot) = slot else {
            info!("drink world: a contest starts at bottle {:08X} ({}): this player watches", s.bottle, bar.key);
            continue;
        };
        let (feet, heading) = dt::mark(bar, slot);
        match phys.as_deref_mut() {
            Some(p) => crate::slots::seat::stand_player(p, &mut player, [feet[0], feet[1]], feet[2], heading),
            None => warn!("drink world: no physics: the player is not moved to the mark"),
        }
        let pov = world.at.map_or(control.pov, |a| a.pov);
        control.weapon_out = false;
        control.pov = Pov::Third;
        let players = s.drinkers.iter().enumerate().filter(|(_, d)| matches!(d.who, Who::Player(_))).fold(0u8, |m, (i, _)| m | 1 << i);
        world.at = Some(AtTable { bottle: s.bottle, bar, slot, pov, held: false, over: false, dancing: false, players });
        world.joined += 1;
        // Every drinker sees the contest from across the counter, the drinkers' fronts.
        let view = contest_view(bar, s.drinkers.len(), phys.as_deref_mut());
        world.shot = Some(view);
        let ([cx, cy, cz], [lx, ly, lz]) = (view.camera, view.look_at);
        info!("drink world: {}: the contest camera at ({cx:.0}, {cy:.0}, {cz:.0}) looks across the counter at the drinkers ({lx:.0}, {ly:.0}, {lz:.0})", bar.key);
        info!(
            "drink world: {}: this player drinks in slot {slot} of {}, at mark ({:.0}, {:.0}, {:.0}) facing {:.0} deg; weapon away, view outside",
            bar.key,
            s.drinkers.len(),
            player.feet[0],
            player.feet[1],
            player.feet[2],
            heading.to_degrees()
        );
    }
}

/// The contest's events for this player: a drink at each shrink, the body laid down when
/// passing out.
#[allow(clippy::too_many_arguments)]
fn events(
    mut events: MessageReader<DrinkEvent>,
    mut world: ResMut<DrinkWorld>,
    (mut drinks, mut stop): (MessageWriter<ContestDrink>, MessageWriter<ContestDrinkStop>),
    mut emotes: MessageWriter<crate::emotes::EmoteAsk>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: ResMut<SimState>,
    mut player: ResMut<Player>,
    (mut phys, mut control): (Option<ResMut<PhysState>>, ResMut<PlayerControl>),
    time: Res<Time>,
) {
    let w = &mut *world;
    for e in events.read() {
        let Some(at) = w.at.as_mut().filter(|a| a.bottle == e.bottle && !a.over) else { continue };
        match e.event {
            Event::Shrink { slot, step, .. } if slot == at.slot && !at.held => {
                let Some(item) = sim.forms.by_edid(dt::BOTTLE_EDID) else { continue };
                drinks.write(ContestDrink { item: item.0 });
                w.drinks += 1;
                info!("drink world: {}: drink {step}: this player drinks", at.bar.key);
            }
            Event::PassedOut { slot, why } if slot == at.slot && !at.held => {
                let shove = tip(dt::mark(at.bar, at.slot).1);
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { continue };
                let down = with_world(rt, &mut sim, |rt| rt.game.knock_down(FormId::PLAYER_REF, None, shove));
                if down {
                    rt.game.extra.entry(FormId::PLAYER_REF).or_default().unconscious = true;
                    at.held = true;
                    w.passed_out += 1;
                }
                info!(
                    "drink world: {}: this player passes out ({why:?}): {}, tipped ({:.0}, {:.0}, {:.0}) away from the counter",
                    at.bar.key,
                    if down { "laid down and held until the contest is over" } else { "could not be laid down" },
                    shove[0],
                    shove[1],
                    shove[2]
                );
            }
            Event::Winner { slot: Some(winner), .. } if winner < 8 && at.players & (1 << winner) != 0 => {
                // Every drinker at the table sees a player's win through the stage camera.
                let view = stage_view(at.bar, phys.as_deref_mut());
                w.stage = Some(view);
                w.stage_until = time.elapsed_secs() + stage_seconds();
                if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                    rt.game.other.alt_locks.insert(STAGE_LOCK_KEY.to_string(), [false; 7]);
                }
                let ([cx, cy, cz], [lx, ly, lz]) = (view.camera, view.look_at);
                info!("drink world: {}: player slot {winner} wins: the win camera at ({cx:.0}, {cy:.0}, {cz:.0}) looks at the stage ({lx:.0}, {ly:.0}, {lz:.0}), the fill light over it", at.bar.key);
                if winner != at.slot || at.held {
                    continue;
                }
                let Some(emote) = crate::emotes::by_key(WIN_DANCE) else {
                    warn!("drink world: no emote {WIN_DANCE}: the winner does not dance");
                    continue;
                };
                stop.write(ContestDrinkStop);
                // Off the mark onto the stage, facing the camera.
                let st = dt::stage(at.bar);
                if let Some(p) = phys.as_deref_mut() {
                    crate::slots::seat::stand_player(p, &mut player, [st.feet[0], st.feet[1]], st.feet[2], st.heading);
                    info!("drink world: {}: the winner steps onto the stage ({:.0}, {:.0}) facing {:.0} deg, the camera", at.bar.key, st.feet[0], st.feet[1], st.heading.to_degrees());
                }
                control.weapon_out = false;
                emotes.write(crate::emotes::EmoteAsk::Play { emote, cancel_after: None, variant: None });
                at.dancing = true;
                w.dances += 1;
                info!("drink world: {}: this player wins: the drink ends, the {WIN_DANCE} until the contest's end", at.bar.key);
            }
            _ => {}
        }
    }
}

/// The contest is over (its end, or its screen gone): the held body gets up; the view
/// before the contest comes back once the player stands.
fn ended(
    mut ends: MessageReader<DrinkEnded>,
    screen: Res<DrinkScreen>,
    state: Res<State<PlayState>>,
    mut world: ResMut<DrinkWorld>,
    mut script: Option<ResMut<ScriptState>>,
    (mut control, mut emotes): (ResMut<PlayerControl>, MessageWriter<crate::emotes::EmoteAsk>),
    (mut since, time): (Local<u32>, Res<Time>),
) {
    let w = &mut *world;
    let Some(at) = w.at.as_mut() else {
        ends.clear();
        *since = 0;
        return;
    };
    let mut over = ends.read().any(|e| e.bottle == at.bottle);
    let mut gone = false;
    // No screen for a few frames while at a table: the contest went (a load, a
    // disconnect) without its end.
    *since = if screen.0.as_ref().is_some_and(|d| d.bottle == at.bottle) { 0 } else { *since + 1 };
    if !at.over && *since > 5 && *state.get() == PlayState::Playing {
        info!("drink world: {}: the contest's screen is gone: treated as over", at.bar.key);
        over = true;
        gone = true;
    }
    if over && !at.over {
        at.over = true;
        if w.shot.take().is_some() {
            info!("drink world: {}: the contest is over: the contest camera lets go", at.bar.key);
        }
        // A contest gone without its end (a load, a disconnect) takes the win shot with it.
        if gone || *state.get() != PlayState::Playing {
            w.stage_until = 0.0;
        }
        if at.held {
            info!("drink world: {}: the contest is over: this player stays down until the win shot lets go", at.bar.key);
        } else {
            info!("drink world: {}: the contest is over: this player was still standing", at.bar.key);
        }
        return;
    }
    if !at.over {
        return;
    }
    // The win shot and the dance hold until the winner's screen closes, then let go on
    // every screen at once; a passed-out player lies where it fell until then [design: in a
    // two-player match the loser got up behind the dancing winner otherwise].
    if !wake_due(w.stage.is_some(), time.elapsed_secs(), w.stage_until) {
        return;
    }
    if w.stage.take().is_some() {
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.other.alt_locks.remove(STAGE_LOCK_KEY);
        }
        info!("drink world: {}: the contest is over: the win camera lets go, the messages with it", at.bar.key);
    }
    if std::mem::take(&mut at.held) {
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.extra.entry(FormId::PLAYER_REF).or_default().unconscious = false;
        }
        w.woke += 1;
        info!("drink world: {}: the contest is over: this player wakes and gets up", at.bar.key);
    }
    if std::mem::take(&mut at.dancing) {
        emotes.write(crate::emotes::EmoteAsk::Cancel);
        info!("drink world: {}: the contest is over: the dance ends, back to standing", at.bar.key);
    }
    // Up again (the knockdown over, its get-up clip played): the view comes back.
    let down = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.knockout(FormId::PLAYER_REF).is_some());
    if down {
        return;
    }
    control.pov = at.pov;
    info!("drink world: {}: this player stands again; the view is {:?} again", at.bar.key, at.pov);
    w.at = None;
}

/// Whether the contest's end may go on now (the held body wake, the win shot let go):
/// not while a win shot is up and its time (`until`, the app's seconds) not yet come.
fn wake_due(stage_up: bool, now: f32, until: f32) -> bool {
    !stage_up || now >= until
}

/// [`NVF_PLAY_TEST_DRINK_TABLE`](self): a solo contest at the first bar's bottle.
/// `NVF_PLAY_TEST_EXTRA_GAMES=<seconds>:on|off[,...]`.
fn parse_extra_aid(v: &str) -> Vec<(f32, bool)> {
    v.split(',')
        .filter_map(|i| {
            let (t, w) = i.trim().split_once(':')?;
            let on = match w.trim().to_ascii_lowercase().as_str() {
                "on" | "1" => true,
                "off" | "0" => false,
                _ => return None,
            };
            Some((t.trim().parse().ok()?, on))
        })
        .collect()
}

/// What decides whether [`props`] has work: the row, and which cells are loaded (a sum
/// standing for them).
pub fn props_key(on: bool, loaded: impl Iterator<Item = u32>) -> (bool, u64) {
    (on, loaded.fold(0u64, |a, c| a.wrapping_add(u64::from(c)).rotate_left(7)))
}

/// Keeps the prop as the Extra co-op games row says (`fnv_game::drink_table::ensure`): the
/// game's flag follows the row, and when the row or the loaded cells change the pieces are
/// made, enabled or disabled [design: re-evaluated as the host changes the row].
fn props(mut extra: Option<ResMut<ExtraGames>>, mut script: Option<ResMut<ScriptState>>, mut sim: ResMut<SimState>, mut last: Local<Option<(bool, u64)>>, time: crate::pause::AidTime, mut aid: Local<Option<Vec<(f32, bool)>>>) {
    // The test aid: the host's row changed at the given times, as the Lobby page would.
    let due = aid.get_or_insert_with(|| std::env::var("NVF_PLAY_TEST_EXTRA_GAMES").map(|v| parse_extra_aid(&v)).unwrap_or_default());
    if let (Some(now), Some(games)) = (time.world_secs(), extra.as_deref_mut()) {
        due.retain(|&(t, on)| {
            if t > now {
                return true;
            }
            info!("drink world: test aid turns the extra co-op games {}", if on { "on" } else { "off" });
            games.set_own(on);
            false
        });
    }
    let on = extra_games::enabled(extra.as_deref());
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    let key = props_key(on, rt.game.loaded_cells.iter().map(|c| c.0));
    rt.game.extra_games = on;
    if *last == Some(key) {
        return;
    }
    *last = Some(key);
    let made = with_world(rt, &mut sim, |rt| dt::ensure(&mut rt.game));
    info!("drink world: the extra co-op games are {}: {} piece(s) made", if on { "on" } else { "off" }, made.len());
}

fn test_aid(time: crate::pause::AidTime, mut done: Local<bool>, mut script: Option<ResMut<ScriptState>>, mut sim: ResMut<SimState>, mut start: MessageWriter<DrinkStart>, mut link: ResMut<DrinkLink>, state: Res<State<PlayState>>) {
    if *done || *state.get() != PlayState::Playing {
        return;
    }
    let Some((at, seed, skill, npcs)) = std::env::var("NVF_PLAY_TEST_DRINK_TABLE").ok().and_then(|v| {
        let mut it = v.trim().split(':');
        let at: f32 = it.next()?.trim().parse().ok()?;
        let seed: u64 = it.next()?.trim().parse().ok()?;
        let skill: Option<f32> = it.next().and_then(|s| s.trim().parse().ok());
        let npcs: usize = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        Some((at, seed, skill, npcs))
    }) else {
        *done = true;
        return;
    };
    if time.world_secs().is_none_or(|t| t < at) {
        return;
    }
    let Some(rt) = script.as_mut().and_then(|s| s.rt.as_mut()) else { return };
    let Some(bottle) = dt::BARS.first().map(|b| b.bottle()) else { return };
    if sim.world.peek(bottle).is_none() {
        return;
    }
    *done = true;
    let mut drinkers = vec![crate::drink_contest::player_drinker(rt, &mut sim, 0, tr("You"))];
    if npcs > 0 {
        let me = sim.world.peek(FormId::PLAYER_REF).map_or([0.0; 3], |s| s.pos);
        // Only people drink (no creature, child, dead, out cold or fighting actor).
        let near = with_world(rt, &mut sim, |rt| crate::drink_contest::near_with_fit(&rt.game));
        for r in crate::drink_contest::nearest_drinkers(near, me, npcs.min(dt::MARKS - 1)) {
            drinkers.push(crate::drink_contest::npc_drinker(rt, &mut sim, r));
        }
    }
    if let Some(k) = skill {
        link.aid_skill = Some(k.clamp(0.0, MAX_AID_SKILL));
    }
    info!("drink world: test aid starts a contest at bottle {:08X} (seed {seed}, skill {skill:?}, {} NPC(s))", bottle.0, drinkers.len() - 1);
    start.write(DrinkStart { bottle: bottle.0, drinkers, seed, stake: 0 });
}

fn report(mut exit: MessageReader<AppExit>, world: Res<DrinkWorld>) {
    if exit.read().next().is_none() {
        return;
    }
    if world.joined > 0 {
        info!("drink world summary: {} contest(s) joined, {} drink(s), {} pass-out(s), {} wake-up(s), {} win dance(s){}", world.joined, world.drinks, world.passed_out, world.woke, world.dances, if world.at.is_some_and(|a| a.held) { "; still held down at exit" } else { "" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Prospector Saloon's bar end as `fnvtool phys cell` measured it, 2026-11-13
    /// [observed]: the side wall `NVGSWallONLY`, its face at x -19.8 from its
    /// end at y -656 northwards (rays east at the waist and at 3564 hit it from y -650 to
    /// -470, none at y -660 and south); the counter's outline at the waist (3500) from the
    /// wall round its curve to its long run; its top at 3528.1; the two bar stools at
    /// (-134, -578) and about (-277, -428), both under 50 high.
    const SIDE_WALL_X: f32 = -19.8;
    const SIDE_WALL_END_Y: f32 = -656.0;
    const COUNTER_OUTLINE: [[f32; 2]; 16] = [
        [-20.0, -562.4],
        [-66.0, -560.0],
        [-129.0, -550.0],
        [-144.0, -540.0],
        [-158.0, -530.0],
        [-172.0, -520.0],
        [-186.0, -510.0],
        [-197.0, -500.0],
        [-204.0, -490.0],
        [-211.0, -480.0],
        [-219.0, -470.0],
        [-226.0, -460.0],
        [-237.0, -440.0],
        [-254.0, -400.0],
        [-265.0, -340.0],
        [-265.0, -150.0],
    ];
    const COUNTER_TOP: f32 = 3528.1;

    /// Where a level ray from `o` along `d` (flat, unit) first meets the side wall, or the
    /// counter when it runs below the counter's top, if within `max`.
    fn first_hit(o: [f32; 3], d: [f32; 2], max: f32) -> Option<f32> {
        let mut best: Option<f32> = None;
        let mut take = |t: f32| {
            if t > 1e-3 && t <= max && best.is_none_or(|b| t < b) {
                best = Some(t);
            }
        };
        if d[0].abs() > 1e-6 {
            let t = (SIDE_WALL_X - o[0]) / d[0];
            if o[1] + d[1] * t >= SIDE_WALL_END_Y {
                take(t);
            }
        }
        if o[2] < COUNTER_TOP {
            for w in COUNTER_OUTLINE.windows(2) {
                let ([ax, ay], [bx, by]) = (w[0], w[1]);
                let (ex, ey) = (bx - ax, by - ay);
                let den = d[0] * ey - d[1] * ex;
                if den.abs() < 1e-6 {
                    continue;
                }
                let t = ((ax - o[0]) * ey - (ay - o[1]) * ex) / den;
                let u = ((ax - o[0]) * d[1] - (ay - o[1]) * d[0]) / den;
                if (0.0..=1.0).contains(&u) {
                    take(t);
                }
            }
        }
        best
    }

    /// The bar room's hanging light BasementLightKeyNeutral [observed: `fnvtool world refs
    /// --cell GSProspectorSaloonInterior` for the placed light and `fnvtool esm decode --edid
    /// BasementLightKeyNeutral` (LIGH), 2026-11-13].
    const LAMP: [f32; 3] = [-96.0, -530.0, 3614.0];

    /// The contest view [design: the drinkers seen from the front]: from the
    /// contest camera across the counter, the line to every drinker's chest stays over the
    /// counter's top, meets no side wall and passes the hanging lamp by more than 30; and
    /// no mark has its body facing a wall [design: a test
    /// frame looked along the wall otherwise].
    #[test]
    fn the_contest_view_sees_every_drinker_across_the_counter_and_none_faces_a_wall() {
        let bar = &dt::BARS[0];
        for n in 1..=dt::MARKS {
            let view = contest_view(bar, n, None);
            let cam = view.camera;
            assert!(cam[0] < SIDE_WALL_X - 20.0, "{n}: the camera {cam:?} is in the side wall");
            for slot in 0..n {
                let (feet, _) = dt::mark(bar, slot);
                let chest = [feet[0], feet[1], feet[2] + dt::CONTEST_LOOK_UP];
                assert!(chest[2] > COUNTER_TOP && cam[2] > COUNTER_TOP, "{n}: the line to slot {slot} runs into the counter");
                let (dx, dy) = (chest[0] - cam[0], chest[1] - cam[1]);
                let len = dx.hypot(dy);
                let hit = first_hit(cam, [dx / len, dy / len], len);
                assert!(hit.is_none(), "{n}: the line to slot {slot} meets the side wall {hit:?} out");
                let d = [chest[0] - cam[0], chest[1] - cam[1], chest[2] - cam[2]];
                let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                let t = (((LAMP[0] - cam[0]) * d[0] + (LAMP[1] - cam[1]) * d[1] + (LAMP[2] - cam[2]) * d[2]) / dd).clamp(0.0, 1.0);
                let near = [cam[0] + d[0] * t - LAMP[0], cam[1] + d[1] * t - LAMP[1], cam[2] + d[2] * t - LAMP[2]];
                let gap = (near[0] * near[0] + near[1] * near[1] + near[2] * near[2]).sqrt();
                assert!(gap > 30.0, "{n}: the line to slot {slot} passes the lamp {gap:.0} off");
            }
        }
        for slot in 0..dt::MARKS {
            let (feet, heading) = dt::mark(bar, slot);
            let (s, c) = heading.sin_cos();
            let eye = [feet[0], feet[1], feet[2] + crate::player::EYE_HEIGHT];
            assert!(first_hit(eye, [s, c], 2000.0).is_none_or(|t| t > 60.0), "slot {slot} faces a wall");
        }
    }

    #[test]
    fn the_extra_games_aid_reads_its_times() {
        assert_eq!(parse_extra_aid("3:on, 20:off,x:on,4:maybe"), [(3.0, true), (20.0, false)]);
    }

    /// Nothing is made or offered unless the row is on: the key changes with the row and with
    /// the loaded cells only.
    #[test]
    fn the_props_follow_the_row_and_the_loaded_cells() {
        let cells = [0x10u32, 0x20, 0x30];
        let off = props_key(false, cells.into_iter());
        let on = props_key(true, cells.into_iter());
        assert_ne!(off, on, "the row changing is a change");
        assert_eq!(off, props_key(false, cells.into_iter()), "nothing changed: nothing to do");
        assert_ne!(on, props_key(true, [0x10u32, 0x20].into_iter()), "a cell loading is a change");
        assert_eq!(dt::wanted_action(off.0), dt::Wanted::Hide);
        assert_eq!(dt::wanted_action(on.0), dt::Wanted::Make);
    }

    /// A passed-out loser never gets up while the win shot is up: only at its release,
    /// or at once when there is no win shot (a draw, a contest gone).
    #[test]
    fn the_loser_stays_down_until_the_win_shot_lets_go() {
        let until = 105.45;
        for now in [100.0, 103.0, 105.0, 105.44] {
            assert!(!wake_due(true, now, until), "{now}");
        }
        assert!(wake_due(true, until, until));
        assert!(wake_due(true, 106.0, until));
        assert!(wake_due(false, 100.0, until));
    }

    #[test]
    fn a_passing_out_body_is_tipped_backwards_away_from_the_counter() {
        // Facing north (+y), the counter ahead: tipped south.
        let v = tip(0.0);
        assert!(v[1] < 0.0 && v[0].abs() < 1e-3);
        assert!(((v[0] * v[0] + v[1] * v[1]).sqrt() - TIP_SPEED).abs() < 1e-3);
        assert_eq!(v[2], TIP_RISE);
        // Every saloon mark: away from the bottle on the counter.
        let bar = &dt::BARS[0];
        for slot in 0..dt::MARKS {
            let (p, h) = dt::mark(bar, slot);
            let v = tip(h);
            assert!(v[0] * (bar.top[0] - p[0]) + v[1] * (bar.top[1] - p[1]) < 0.0, "slot {slot}");
        }
    }
}
