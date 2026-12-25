//! Co-op replication, the test build's engine side (docs/design/coop-replication.md):
//! the host's world is the one world, and each guest's game draws it.
//!
//! - **Change log (§6.1, phase 2).** The host's `fnv_sim::World` keeps the references
//!   written to (`World::set_tracking`, `take_touched`). Every [`TICK`] the host reads
//!   the components of the touched ones (and every [`SWEEP`] of all it holds near each
//!   guest, so a reference coming into a guest's area goes too), and sends each guest
//!   what differs from what it last sent that guest ([`nvf_coop::repl::Shadow`]), on the
//!   reliable stream. A value still as the plugins place it is not sent: both games
//!   have it. A guest's area takes in the enable parents of what is in it, wherever
//!   they stand (`in_area_or_enabling`, issue #7743: the host's Wild Wasteland
//!   enabler is far from the items it enables).
//! - **Desync detector.** Every [`DIGEST_EVERY`] a guest hashes what it holds of the
//!   references it has made in its area; the host compares with its own, logs each one
//!   that differs (`replication desync:`) and sends it whole again. That also takes
//!   back what the guest's own save had changed there.
//! - **Looks (phase 1).** For each actor in the guest's area: its base, the level and rolls of
//!   its leveled picks, and the items it wears and holds (`World::wear_as` on the guest).
//!   Worn items come from the actor's inventory, rolled with the world's sequential
//!   random numbers, so two games disagree on them; they are sent.
//! - **Actors (phase 3).** The moving actors go on the compact stream, 18 bytes each,
//!   at 20, 10 or 3 Hz by distance and view, only when their pose changed (and once a
//!   second while they stand), in place of the old `Npcs` message.
//! - **Loot stays per-player [design], unless the host turns Shared loot on** (the Lobby row
//!   `shared-loot`, [`Repl::shared_items`]). Container and corpse contents are not
//!   sent, and a loose item one player takes stays for the others (its `deleted` flag is
//!   not replicated nor compared). With Shared loot on, an item of the world is the host's
//!   one copy like a player's drop: its `deleted` flag goes to everyone, and a guest's pickup
//!   of it is asked of the host ([`Loose::Took`]); containers and bodies are `super::loot`.
//! - **Players' drops are shared [design].** An item a player
//!   drops (`RefState::player_drop`) has one copy, in the host's world: every player sees
//!   it ([`Value::Item`]) and its `deleted` flag goes to all, so whoever takes it takes it
//!   for everyone. A guest's drop goes to the host once it comes to rest
//!   ([`Loose::Dropped`]); the host makes it and tells the guest its number
//!   ([`Loose::Made`]), and the guest's own copy takes that number. A guest's pickup is
//!   a request to the host ([`Loose::Took`]); the host's world decides who was first
//!   ([`decide_take`]) and answers every request: [`Loose::Granted`] to the one that was,
//!   [`Loose::Refused`] to any other. The guest's own game puts the item in its inventory
//!   at once, so it is taken out again ([`hold_pickup`]) and held until the host answers:
//!   only a grant puts it back in ([`settle_pickup`]), a refusal drops it, so two players
//!   grabbing one item leave it with exactly one and nothing is doubled. The host's save
//!   keeps them.
//! - **An NPC's death drop is the host's [design].** The weapon a dying NPC drops is made
//!   once, in the host's world, marked as a shared drop (`World::drop_death_weapon`), so it
//!   goes to the guests like a player's and one pickup takes it for everyone; a guest's
//!   game makes none of its own (`nvf_play::coop_downed::CoopSeat`). No player's actor,
//!   stand-in or puppet, drops a weapon in any game.
//! - **The host checks the guests [design].** A guest's carry, drop and pickup and its
//!   digest's resends are checked against the host's world first (`super::checks`): a
//!   carry of a loaded loose object in the guest's space, a step at a time; a drop in
//!   the guest's space, at most [`super::checks::DROPS_KEPT`] of a guest's lying at once
//!   (the oldest goes); a pickup of a player's drop within reach (a refused one is given
//!   back, as a late one is); at most [`super::checks::FORCED_PER_SECOND`] resends a
//!   second. A refusal is counted and logged (`co-op check:`), the guest is marked on the
//!   link (`Link::note_bad`), and the message dropped. A refused drop gets no answer: the
//!   guest keeps its local copy, its own and not the world's [design: `Loose::Refused`
//!   gives a pickup back by taking it out of the guest's inventory, which a drop is not in,
//!   so it would take other items].
//! - **Players' acts relayed after the checks [design].** A guest's door, unlock and
//!   revive of another guest reach the host alone; the host passes each on
//!   (`Link::relay_door`, `relay_unlock`, `relay_revive`) once its check passes
//!   (`super::take_events`).
//! - **Destroyed references are the host's [design].** A door or activator the host's game
//!   destroyed (`SetDestroyed 1`, or a destruction stage with the Destroy flag) cannot be
//!   activated ([`Value::Destroyed`]). A guest's quest scripts do not destroy references,
//!   so without this the guest's copy stayed usable: after the Hoover Dam battle the
//!   tower door the host's story destroyed still let the guest through [observed: a co-op
//!   play session on 2026-12-06]. Every destroyed reference goes to every guest whatever
//!   its place ([`destroyed_changes`]), so a guest that joins, or comes back, has them all;
//!   one the host makes whole again goes as not destroyed.
//! - **Perf.** Every [`PERF_EVERY`] a `replication perf:` line on each side.
//!
//! Solo: every system returns at once without a lobby (R1).

use super::*;
use fnv_extender::nvse_data::is_clone_alias;
use nvf_coop::repl::{self, comp, ActorPose, Blast, Change, Digest, Effect, Impact, ItemData, Loose, PoseBone, Shadow, Shot, ShotGate, Value};
use std::collections::BTreeSet;
use std::time::Instant;
use bevy::text::FontSize;

/// A script's move of the host to where it was just moved (within [`SUMMON_NEAR`] units,
/// within this many seconds) takes no guest again.
const SUMMON_SAME: f32 = 2.0;
const SUMMON_NEAR: f32 = 64.0;
/// How long a guest that was summoned counts as being at the summon's place, though it
/// still reports the old one while it loads (`settled_guests`) [design].
const SUMMON_SETTLE: f32 = 15.0;

/// What the guests are told of shared faction standing (`Effect::Standing`,
/// `fnv_game::coop_standing`): whether it is on, and the host's real reputations
/// (infamy, fame) by reputation form; off, nothing.
type Standing = (bool, Vec<(u32, [f32; 2])>);

fn standing_of(g: &fnv_game::game::Game) -> Standing {
    if !g.coop_standing.on {
        return (false, Vec::new());
    }
    (true, g.standing_to_share().into_iter().map(|(rep, [infamy, fame])| (rep.0, [infamy as f32, fame as f32])).collect())
}

/// Whether two summons go to the same place.
fn same_summon(a: &Effect, b: &Effect) -> bool {
    match (a, b) {
        (Effect::Summon { interior: i1, world: w1, pos: p1, .. }, Effect::Summon { interior: i2, world: w2, pos: p2, .. }) => {
            i1 == i2 && w1 == w2 && ((p1[0] - p2[0]).powi(2) + (p1[1] - p2[1]).powi(2) + (p1[2] - p2[2]).powi(2)).sqrt() <= SUMMON_NEAR
        }
        _ => false,
    }
}

/// Whether a script's move `since` seconds after `last` is the same trip again.
fn again(since: f32, last: &Effect, now: &Effect) -> bool {
    since < SUMMON_SAME && same_summon(last, now)
}

/// How often the host sends changes and actor poses.
const TICK: f32 = 0.05;
/// How often the host goes over every reference it holds near each guest.
const SWEEP: f32 = 1.0;
/// How often a guest sends its digest.
const DIGEST_EVERY: f32 = 3.0;
/// A reference changed this recently is in flight, not out of step (`Repl::sent_at`)
/// [design: two digests].
const SETTLE: f32 = 2.0 * DIGEST_EVERY;
/// How often each side writes its perf line.
const PERF_EVERY: f32 = 5.0;
/// A guest's area: its interior cell, or this far around it outdoors (game units).
pub(super) const REACH: f32 = 9000.0;
/// A standing actor's pose goes again this often, so the guest keeps it.
const KEEP_ALIVE: f32 = 1.0;

/// How often (seconds) a pose goes again unchanged, for an actor `distance` from the guest.
/// One in a fight goes at its full rate: a guest draws an actor as far behind as its poses
/// come apart, so one that stood still to swing was drawn 0.6 s behind when it next charged
/// (#6393) [observed: Chet in his store, 2026-12-22].
fn sent_again(fights: bool, distance: f32) -> f32 {
    if fights && distance <= repl::FIGHT_REACH { 1.0 / repl::FIGHT_HZ } else { KEEP_ALIVE }
}
/// How often a guest sends the pose of what it carries (seconds).
const CARRY_EVERY: f32 = 0.05;
/// A dropped or thrown object is followed at most this long before its last pose goes.
const CARRY_FALL_MAX: f32 = 10.0;
/// The most a reliable item takes (under `rel::ITEM_MAX`).
const ITEM: usize = 1000;
/// Env var: the host's numbers in the window's corner.
pub const HUD_ENV: &str = "NVF_REPLICATION_HUD";
/// Env var (a test aid): the perf line also without a lobby, the solo baseline the
/// host's numbers are compared with. Without it solo runs none of this module.
pub const PERF_ENV: &str = "NVF_REPLICATION_PERF";

pub(super) fn solo_perf() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var(PERF_ENV).is_ok_and(|v| v == "1"))
}

impl Repl {
    /// A guest's digest goes on its next frame (the syncing screen's ask follows it on
    /// the same stream, so what its own save changed in its area is sent back first).
    pub(super) fn digest_now(&mut self) {
        self.last_digest = f32::MIN;
    }

    fn refresh_actor_area(&mut self, id: u8, place: Place, feet: [f32; 3]) {
        if area_changed(self.actor_area.insert(id, (place, feet)), place, feet) {
            self.poses.remove(&id);
        }
    }
}

/// One hurt NPC's Health in the host's world, as `share_npcs` reads it: what each guest's
/// enemy health bar takes (`Value::Health`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Vitals {
    pub cur: f32,
    pub full: f32,
    pub dt: f32,
    pub dr: f32,
    /// Whom it is in combat with, if anyone (its combat target).
    pub target: Option<u32>,
}

/// The `Value::Health` of an NPC for the guest whose stand-in actor is `stand_in`, if
/// there is one to send: its Health while it is hurt, and once, with a full value of 0,
/// when it no longer is (`was`: what that guest was last sent of it), so the guest forgets
/// it. Nothing for one never hurt: a full-health actor costs no bytes. `resend`: the host
/// sends this actor to the guest again (a desync, `force_ref`, which drops what the guest
/// was last sent), so its Health goes again too, or its absence: the forget.
pub(super) fn health_value(vitals: Option<&Vitals>, stand_in: Option<FormId>, was: Option<&Value>, resend: bool) -> Option<Value> {
    match vitals {
        Some(v) => Some(Value::Health { cur: v.cur, full: v.full, dt: v.dt, dr: v.dr, fighting: stand_in.is_some_and(|s| v.target == Some(s.0)) }),
        None => match was {
            Some(Value::Health { full, .. }) if *full > 0.0 => Some(forget_health()),
            _ if resend => Some(forget_health()),
            _ => None,
        },
    }
}

/// Whether an actor's Health goes again whatever the guest was last sent: only one the guest
/// may hold a hurt Health of (`held`: sent hurt, not yet forgotten), and only when it was
/// forced (`force_ref`) or the host holds nothing of it for this guest (a Sync or a rejoin
/// wiped the shadow). The guest's own copy may then keep the old Health of an actor that
/// left the list hurt and came back at full health. An actor never sent hurt costs nothing.
pub(super) fn health_resend(forced: bool, shadow: &Shadow, reference: u32, held: bool) -> bool {
    held && (forced || shadow.of(reference).next().is_none())
}

/// The word that an actor is no longer hurt: a full value of 0.
fn forget_health() -> Value {
    Value::Health { cur: 0.0, full: 0.0, dt: 0.0, dr: 0.0, fighting: false }
}

/// The references a guest holds a hurt Health of that the host no longer draws (`present`:
/// the actors it sends this round): one left the host's list while hurt (unloaded, away from
/// every player), and the guest must not keep showing its old health. Each gets the forget.
pub(super) fn gone_health(shadow: &Shadow, present: &HashSet<u32>) -> Vec<(u32, Value)> {
    shadow
        .refs_with(comp::HEALTH)
        .into_iter()
        .filter(|r| !present.contains(r))
        .filter(|r| shadow.of(*r).any(|v| matches!(v, Value::Health { full, .. } if *full > 0.0)))
        .map(|r| (r, forget_health()))
        .collect()
}

/// What the host reads of an actor's Health for the guests: `cur` now, `full` its most,
/// `dead`, `was_hurt` (it was hurt at the last reading). The Health to send, if any: a hurt
/// one's own, a dead one's 0 (it was hurt, or its Health is below its full: it was killed,
/// and the guest must not read it as full), nothing for the unhurt.
pub(super) fn vitals_reading(dead: bool, was_hurt: bool, cur: f32, full: f32) -> Option<f32> {
    if dead {
        (was_hurt || cur < full).then_some(0.0)
    } else {
        (cur < full).then_some(cur)
    }
}

#[derive(Default)]
pub(super) struct Repl {
    /// A guest's: where the host's script moved the host's player (interior cell or 0,
    /// worldspace, feet, yaw): this guest goes there too (`coop::leash`).
    pub summon: Option<(u32, u32, [f32; 3], f32)>,
    /// The host's: the friendly-fire rule as last sent to the guests (`None`: send it).
    rules_sent: Option<bool>,
    /// The host's: the protected companion roster as last sent, and when it was last
    /// rebuilt (twice a second is soon enough for a companion hired or dismissed).
    hit_companions_sent: Option<BTreeSet<FormId>>,
    hit_companions_at: f32,
    /// A guest's: the roster being received, until its last entry.
    hit_companions_in: Option<BTreeSet<FormId>>,
    /// The extra games choice last sent to the guests (`games`).
    games_sent: Option<bool>,
    /// The lobby settings last sent to the guests (`games::sync_lobby_settings`).
    lobby_sent: Option<Vec<(String, String)>>,
    /// The shared faction standing last sent to the guests (`fnv_game::coop_standing`).
    standing_sent: Option<Standing>,
    /// Shared loot is on in this session (`loot::tick`): the items lying in the world are the
    /// host's one copy ([`world_values`], [`apply`], [`host_loose`]).
    pub(super) shared_items: bool,
    /// Shared loot's messages heard this frame (the sender; 0 for the host's), and what the
    /// host and this guest keep of it.
    pub(super) loot_in: Vec<(u8, nvf_coop::loot::Loot)>,
    pub(super) loot: super::loot::State,
    /// The host's: each guest's perks as its game last told them, until the guest's actor
    /// holds them (`fnv_game::Game::set_coop_perks`).
    perks_in: HashMap<u8, Vec<u32>>,
    /// A guest's: the perks it last told the host, and when (resent when they change, when
    /// the stream starts again and now and then).
    perks_sent: Option<(f32, Vec<u32>)>,
    /// The host's: guests whose stream started again, to be told the animation group
    /// each reference was last asked to play (a rocket bay a script opened before they
    /// joined stays open for them).
    anims_for: Vec<u8>,
    /// The host's: where its player stood at the end of the last frame, so a script's move
    /// takes along only the guests that were within sight of it ([`fnv_game::coop::STORY_NEAR`]).
    host_was: Option<(Place, [f32; 3])>,
    /// The host's: the last script's move that took no guest along, and when: the same
    /// move again within [`SUMMON_SAME`] is the same trip (a script moved the host 13
    /// times in one second, each logged "player 2 too far" otherwise) [observed: buckallobill, in game, FNV 1.4.0.525].
    left_behind: Option<(f32, Effect)>,
    /// The host's: body parts gone here, for the guests ([`dismember_out`]); a guest's:
    /// those the host sent, to take off here ([`dismember_in`]).
    dismembered: Vec<Effect>,
    /// The host's: explosions to send on, with the guest each came from (None: this
    /// game's own) so it is not sent back; a guest's: none ([`blasts_out`] sends at once).
    blasts: Vec<(Option<u8>, Option<u8>, Blast)>,
    /// Explosions the other players' games sent, to show and sound here ([`blasts_in`]).
    blasts_in: Vec<Blast>,
    /// The host's: impacts to send on, with the guest each came from (None: this game's
    /// own) so it is not sent back; a guest's: none ([`impacts_out`] sends at once).
    impacts: Vec<(Option<u8>, Impact)>,
    /// Impacts the other players' games sent, to show and sound here ([`impacts_in`]).
    impacts_in: Vec<Impact>,
    /// Mine messages the other side sent (the sender's id: a guest's on the host, 0 on a
    /// guest), with where the sender stood, to act on once the game's checks pass
    /// ([`super::traps::traps`]).
    pub(super) traps_in: Vec<(u8, nvf_coop::repl::Trap, Option<checks::Guest>)>,
    /// The host's: shots of this game that left, to send to the guests in sight of them
    /// ([`shots_out`]); a guest's: none.
    shots: Vec<Shot>,
    /// What lets a shooter's shots through no faster than [`repl::SHOT_GAP`].
    shot_gate: ShotGate,
    /// Shots the host sent, to draw here for show only ([`shots_in`]).
    shots_in: Vec<Shot>,
    /// The host's: guests that asked for the syncing screen's answer (`Effect::Sync`),
    /// with their serial: their whole area goes again at the next sweep, then the answer.
    sync_asked: Vec<(u8, u32)>,
    /// The host's: the last summon each guest was sent, and when ([`same_summon`]).
    summoned: HashMap<u8, (f32, Effect)>,
    /// The host's: guests seen at the place of their last summon; they report their own
    /// place from then on ([`settled_guests`]).
    summon_arrived: BTreeSet<u8>,
    /// A guest's: the serial of the host's last answer to its `Effect::Sync`.
    pub sync_done: Option<u32>,
    /// A guest's: when the stream last set each reference's enabled flag. The host's
    /// presence list, made up to two seconds before and paged, does not undo it
    /// (`coop::STREAM_WINS`: references enabled by the stream at a join were disabled
    /// again by an older list for 6 s otherwise [observed: buckallobill, in game, FNV 1.4.0.525]).
    pub enabled_heard: HashMap<u32, f32>,
    /// The host's: the bodies at rest here, as [`Value::Pose`] by reference
    /// ([`corpses_out`]); a guest's: those the host sent, to lay down here ([`corpses_in`]).
    host_rest: HashMap<u32, Value>,
    poses_in: Vec<(u32, Vec<Option<PoseBone>>)>,
    /// References changed by replication on either side, for
    /// their visuals and collision to follow ([`nvf_play::RefChanged`]).
    refreshed: Vec<u32>,
    // The host's.
    shadows: HashMap<u8, Shadow>,
    /// References to send whole to a guest (a digest differed, or the stream started again).
    forced: HashMap<u8, BTreeSet<u32>>,
    /// The host's: when each reference's last change went to each guest. A digest is
    /// late by up to [`DIGEST_EVERY`] and the trip, so a reference that moves all the
    /// time (a tumbleweed in the wind) always differs from the host's copy by then; one
    /// changed within [`SETTLE`] is not a desync (two tumbleweeds were sent whole again
    /// every digest otherwise, a guest's corrections matching its changes [observed: buckallobill, in game, FNV 1.4.0.525]).
    sent_at: HashMap<u8, HashMap<u32, f32>>,
    dirty: BTreeSet<FormId>,
    last_tick: f32,
    last_sweep: f32,
    /// The NPCs `share_npcs` found this frame, for the actor stream.
    pub host_npcs: Vec<NpcState>,
    /// The host's: what its NPCs did since the last tick, for the guests near them ([`acts`]).
    pub npc_acts: Vec<nvf_coop::acts::Act>,
    /// A guest's: acts of NPCs no pose came of yet, and when they were heard.
    early_acts: Vec<(nvf_coop::acts::Act, f32)>,
    /// The host's: how its NPCs that swam, were in the air or limped move now, and what each
    /// guest was told of it, by reference and tag.
    pub npc_states: Vec<nvf_coop::acts::Act>,
    states_sent: HashMap<u8, HashMap<(nvf_coop::acts::Who, u8), acts::StateSent>>,
    /// The host's: its hurt NPCs' Health as `share_npcs` last read it ([`Vitals`]), by
    /// reference, and when (seconds of `Time`).
    pub host_vitals: HashMap<u32, Vitals>,
    /// The host's: per guest, the actors it was sent a hurt Health of and not yet the forget
    /// (kept through a wiped shadow, which no longer says so).
    health_held: HashMap<u8, HashSet<u32>>,
    pub vitals_at: f32,
    /// Each NPC's attack counter as last seen and when it last changed (seconds of
    /// `Time`): an NPC that just attacked is in a fight for its pose rate ([`fighting`]).
    attack_seen: HashMap<u32, (u8, f32)>,
    /// Each guest's poses as last sent: when, and the pose.
    poses: HashMap<u8, HashMap<u32, SentActor>>,
    /// When the host last traced a sent pose for each reference.
    pose_traced_at: HashMap<u32, f32>,
    /// Where each guest stood at its last actor tick.
    actor_area: HashMap<u8, (Place, [f32; 3])>,
    /// What each guest's area held at the last sweep.
    interest: HashMap<u8, usize>,
    changes_sent: HashMap<u8, u64>,
    desyncs: u64,
    /// The host's: guests whose stream started again and whose first digest has not come.
    /// That digest names what the guest's own save holds unlike the host's world (its
    /// syncing screen sends it before its ask, `syncing`): those go back to it as
    /// corrections, not desyncs.
    starting: BTreeSet<u8>,
    /// The host's: until when (seconds) each guest's first digest round lasts. A digest
    /// goes in items of up to 124 references, so the round, not the first item, is what
    /// is "starting" [design].
    start_round: std::collections::BTreeMap<u8, f32>,
    /// The host's: references a first digest found out of step past the resend cap of its
    /// second, kept to be sent in the next seconds and not counted against the guest.
    start_backlog: std::collections::BTreeMap<u8, std::collections::VecDeque<u32>>,
    /// The host's: what those first digests sent back.
    start_fixes: u64,
    effects_sent: u64,
    // The guest's.
    pub inbox: Vec<Event>,
    /// The guest's: its inbox waits for its own game to be kept (`replicate`), told once.
    held_for_solo: bool,
    /// Per actor: what its Look, Anim and Life said.
    slow: HashMap<u32, Slow>,
    last_digest: f32,
    applied: u64,
    corrections: u64,
    /// The guest's: corrections since the last perf line, by reference and component,
    /// so a run of them names what the host keeps changing.
    corrected: HashMap<(u32, u8), u64>,
    /// The guest's: the place the host last sent for each reference. A new place for one
    /// this game still has where the host put it is the host's object moving (a tumbleweed
    /// in the wind), followed here, not a correction (#5002: three tumbleweeds counted as
    /// about 16 corrections a second each, nearly all of a guest's).
    heard_place: HashMap<u32, Value>,
    poses_heard: u64,
    /// The lowest (here - host) clock difference seen, and the newest round's.
    lag_floor: Option<i64>,
    lag: Vec<f32>,
    effects_played: u64,
    /// A guest's own dropped items not yet at rest: since when, where it
    /// was last seen and since when it has lain there; and those sent to the host.
    drops_waiting: HashMap<u32, (f32, [f32; 3], f32)>,
    drops_sent: BTreeSet<u32>,
    /// A guest's copies of the players' dropped items in the host's world (base, count),
    /// and those the host's world took away (its own pickup or another player's).
    pub(super) shared: HashMap<u32, (u32, i32)>,
    host_took: BTreeSet<u32>,
    /// A guest's pickups the host has not answered: what this game's pickup put in the
    /// inventory, taken out until the host says whose it is (`Loose::Granted`/`Refused`).
    pub(super) held: HashMap<u32, Held>,
    /// A guest's: every reference the host's world sent as a player's dropped item, or
    /// named as its copy of this player's drop (`Loose::Made`), for this session. None of
    /// them is this player's own drop to send ([`own_drops`]), whatever its number (#6098).
    host_items: BTreeSet<u32>,
    /// Players' drops made, taken and refused (both sides).
    pub(super) loose: u64,
    /// Drop, pickup and answer messages a full stream refused, to go again ([`LooseOut`]).
    loose_out: LooseOut,
    /// The object this guest's physics moves (held, or falling after it let go), the
    /// time it was let go, and when its pose last went to the host.
    carrying: Option<(u32, Option<f32>)>,
    last_carry: f32,
    carries_sent: u64,
    // The host's: guests' carried objects put here.
    carries_heard: u64,
    // Both.
    perf: Perf,
}

struct SentActor {
    at: f32,
    pose: ActorPose,
    left: Option<f32>,
}

#[derive(Default)]
struct Slow {
    base: u32,
    level: u16,
    all_levels: bool,
    rolls: u8,
    furniture: u32,
    weapon: u32,
    dead: bool,
    hostile: bool,
    /// Its interior cell or worldspace in the host's world (`net::NpcState::space`).
    space: u32,
}

#[derive(Default)]
struct Perf {
    since: Option<f32>,
    frames: Vec<f32>,
    /// Milliseconds spent in replication, per frame.
    spent: Vec<f32>,
    traffic: HashMap<u8, net::Traffic>,
}

impl Perf {
    fn add_spent(&mut self, ms: f32) {
        if let Some(last) = self.spent.last_mut() {
            *last += ms;
        }
    }
}

/// Every frame: the frame time, and a new slot for the replication time spent in it.
pub(super) fn frame_clock(mut coop: ResMut<Coop>, real: Res<Time<Real>>) {
    if coop.link.is_none() && !solo_perf() {
        return;
    }
    let p = &mut coop.repl.perf;
    p.frames.push(real.delta_secs() * 1000.0);
    p.spent.push(0.0);
}

fn percentile(v: &[f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    s[((s.len() - 1) as f32 * q).round() as usize]
}

fn average(v: &[f32]) -> f32 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f32>() / v.len() as f32
    }
}

/// What a dropped item's inventory entry carries, for the wire ([`ItemData`]): everything
/// the single-player drop and pickup keep on it (`fnv_sim::inventory::Extra`) but the
/// states of being worn or a planted charge, which a drop never carries.
fn data_of(e: &fnv_sim::inventory::Extra) -> ItemData {
    ItemData { condition: e.condition, mods: e.mods, magazine: e.magazine.map(|m| m.min(u32::from(u16::MAX)) as u16), owner: e.owner.map(|o| o.0) }
}

/// The entry's extra data for a dropped item heard from the wire: what was sent, held to
/// bounds (a condition 0 to 1, the three mod slots) however it got here.
fn extra_of(d: &ItemData) -> fnv_sim::inventory::Extra {
    let d = d.clamped();
    // A condition of 1 or more is whole and kept as none, as the inventory keeps it.
    fnv_sim::inventory::Extra { condition: d.condition.filter(|c| *c < 1.0), owner: d.owner.map(FormId), mods: d.mods, magazine: d.magazine.map(u32::from), ..Default::default() }
}

/// The values of reference `r` that every game must agree on (no actor's Look, Life or
/// Anim: those come from the drawn actors): from its state, or its placement when it has
/// none. `None` for a reference neither has.
fn world_values(world: &fnv_sim::World, r: FormId, shared_items: bool) -> Option<Vec<Value>> {
    let placed = world.placed.get(r);
    let (base, st) = match world.peek(r) {
        Some(st) => (st.base, Some(st)),
        None => (placed?.base, None),
    };
    // A reference of a temporary clone belongs to the game that made the clone: the clone's
    // number means another form (or none) in a guest's game, and a guest's save refuses the
    // whole game while it holds one (`Game::checked_snapshot`).
    if is_clone_alias(base) {
        return None;
    }
    let form = world.forms.get(base);
    let data = form.as_deref().map(|b| &b.data);
    let actor = matches!(data, Some(fnv_sim::forms::BaseData::Actor(_)));
    let item = matches!(data, Some(fnv_sim::forms::BaseData::Item(_)));
    let mut out = Vec::with_capacity(5);
    let (enabled, deleted) = match st {
        Some(s) => (s.enabled(), s.deleted()),
        None => (!placed.is_some_and(|p| p.initially_disabled()), false),
    };
    // A player's dropped item is made first on a guest that has not got it (module notes).
    let shared = item && r.is_dynamic() && st.is_some_and(|s| s.player_drop);
    if let (true, Some(s)) = (shared, st) {
        out.push(Value::Item { base: base.0, count: s.count, cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot, data: data_of(&s.extra) });
    }
    // A made reference is made first: a late guest has none of it, and a state set on a
    // reference it does not have yet (a mine gone, disabled) would be lost, leaving the
    // made one live after it (`apply`).
    if let (true, Some(s)) = (!actor && r.is_dynamic() && !item, st) {
        let mine = matches!(data, Some(fnv_sim::forms::BaseData::Projectile { item: Some(_), can_be_disabled: true }));
        // A made reference reaches the guests, a mine (or a charge) at rest among them: the
        // host's world holds the one set (`nvf_play::mines`). A projectile in flight is
        // none (it has no reference).
        if mine || !matches!(data, Some(fnv_sim::forms::BaseData::Projectile { .. })) {
            out.push(Value::Exists { base: base.0, cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot });
        }
    }
    // A loose item one player took is still there for the others (per-player loot), but
    // not one a player dropped, nor any while shared loot is on.
    out.push(Value::Enabled { enabled, deleted: deleted && (!item || shared || shared_items) });
    if !actor {
        let (cell, pos, rot, scale) = match st {
            Some(s) => (s.cell, s.pos, s.rot, s.scale),
            None => {
                let p = placed?;
                (p.cell, p.pos, p.rot, None)
            }
        };
        out.push(Value::Place { cell: cell.map_or(0, |c| c.0), pos, rot, scale: scale.unwrap_or(0.0) });
    }
    if placed.is_some_and(|p| p.teleport.is_none()) && matches!(data, Some(fnv_sim::forms::BaseData::Door(_))) {
        out.push(Value::Open(st.map_or(placed.is_some_and(|p| p.open_by_default), |s| s.open)));
    }
    if let Some(l) = world.lock_of(r) {
        out.push(Value::Lock { has: true, locked: l.locked, level: l.level });
    } else if placed.is_some_and(|p| p.lock.is_some()) {
        out.push(Value::Lock { has: false, locked: false, level: 0 });
    }
    Some(out)
}

/// Whether `v` is what the plugins give `r` (both games have it without being told).
fn is_authored(world: &fnv_sim::World, r: FormId, v: &Value) -> bool {
    let Some(p) = world.placed.get(r) else { return false };
    match v {
        Value::Enabled { enabled, deleted } => *enabled == !p.initially_disabled() && !*deleted,
        Value::Place { cell, pos, rot, scale } => *cell == p.cell.map_or(0, |c| c.0) && *pos == p.pos && *rot == p.rot && *scale == 0.0,
        Value::Open(o) => *o == p.open_by_default,
        Value::Lock { has, locked, .. } => *has == p.lock.is_some() && (*locked || !*has),
        _ => false,
    }
}

/// Whether reference `r` is in the area of a player at `place`, `feet`.
fn in_area(world: &fnv_sim::World, r: FormId, place: Place, feet: [f32; 3]) -> bool {
    let (cell, pos) = match world.peek(r) {
        Some(s) => (s.cell, s.pos),
        None => match world.placed.get(r) {
            Some(p) => (p.cell, p.pos),
            None => return false,
        },
    };
    match place {
        Place::Interior(c) => cell.is_some_and(|x| x.0 == c),
        Place::Exterior(w) => cell.and_then(|c| world.placed.world_of(c)).is_some_and(|x| x.0 == w) && (pos[0] - feet[0]).hypot(pos[1] - feet[1]) <= REACH,
    }
}

// Destruction travels separately from world_values and can survive as Game extra
// state even when a guest never received the reference.
fn shared_destroyed(world: &fnv_sim::World, refs: impl IntoIterator<Item = FormId>) -> BTreeSet<u32> {
    refs.into_iter().filter(|&id| {
        let base = world.peek(id).map(|s| s.base).or_else(|| world.deleted_base(id));
        !base.is_some_and(is_clone_alias)
    }).map(|id| id.0).collect()
}

/// The host's destroyed references as a guest must hold them: each one destroyed that the
/// guest was not sent (a guest that joins, or comes back, was sent none: all of them go), and
/// each one sent as destroyed that is not any more (`SetDestroyed 0`). Not by area: the set
/// is small, and a door destroyed on the far side of a load door must be dead on this side
/// of it too when the guest gets there.
fn destroyed_changes(shadow: &mut Shadow, destroyed: &BTreeSet<u32>) -> Vec<Change> {
    let mut changes = Vec::new();
    let restored: Vec<u32> = shadow.holding(comp::DESTROYED).filter(|(r, v)| **v == Value::Destroyed(true) && !destroyed.contains(r)).map(|(r, _)| r).collect();
    for reference in restored {
        let value = Value::Destroyed(false);
        if shadow.take(reference, &value) {
            changes.push(Change { reference, value });
        }
    }
    for &reference in destroyed {
        let value = Value::Destroyed(true);
        if shadow.take(reference, &value) {
            changes.push(Change { reference, value });
        }
    }
    changes
}

/// Whether reference `r` belongs to the area of a player at `place`, `feet`: it is in it,
/// or it is the enable parent (or a parent's parent) of a reference that is
/// (`children`: `coop::enable_children`). Whether a reference is there follows its
/// parent, and a parent can stand anywhere: Wild Wasteland's items follow one enabler,
/// `WildWastelandEnabler` 0x000ED563, Initially Disabled and enabled by the trait's quest
/// script [documented: docs/spec-notes/dead-on-spawn.md §5.3]. Without this the host's
/// enabler, far from the guest, never reached it, and a guest without the trait had the
/// host's Wild Wasteland items disabled (issue #7743).
fn in_area_or_enabling(world: &fnv_sim::World, children: &HashMap<FormId, Vec<FormId>>, r: FormId, place: Place, feet: [f32; 3]) -> bool {
    in_area(world, r, place, feet) || super::enables_near(children, r, |c| in_area(world, c, place, feet))
}

/// The walker may be in a different cell than its stored placement.
fn actor_in_area(space: u32, pos: [f32; 3], place: Place, feet: [f32; 3]) -> bool {
    space == super::space_of(place)
        && (matches!(place, Place::Interior(_)) || (pos[0] - feet[0]).hypot(pos[1] - feet[1]) <= REACH)
}

fn area_changed(last: Option<(Place, [f32; 3])>, place: Place, feet: [f32; 3]) -> bool {
    last.is_none_or(|(old, was)| {
        old != place
            || (matches!(place, Place::Exterior(_)) && fnv_world::cell_of(was[0], was[1]) != fnv_world::cell_of(feet[0], feet[1]))
            || (0..3).map(|i| (was[i] - feet[i]).powi(2)).sum::<f32>() > HIT_LEAD_TELEPORT.powi(2)
    })
}

/// One guest's changes this tick: each reference of `area` (on a sweep, the host's
/// changed references in the guest's area; else those touched since the last tick) whose
/// values the guest was not sent, and, whole, every reference a digest found out of step
/// (`forced`), among them or not. A value the plugins give the reference goes only when
/// forced or once sent otherwise (both games have it).
///
/// A forced reference the host itself never changed (a book the guest's own save, or its
/// own physics, put elsewhere) is not among a sweep's. It went nowhere when the resend
/// fell on a sweep, as it always does after a syncing screen's ask, and the next digests
/// found it out of step again [observed: buckallobill, in game, FNV 1.4.0.525: a third
/// player's three books flagged twice, 3 s apart].
fn guest_changes(shadow: &mut Shadow, area: &[FormId], forced: &BTreeSet<u32>, values: impl Fn(FormId) -> Option<Vec<Value>>, authored: impl Fn(FormId, &Value) -> bool) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut consider = |rf: FormId, force: bool| {
        let Some(vals) = values(rf) else { return };
        for v in vals {
            let new = shadow.of(rf.0).all(|s| s.comp() != v.comp());
            if !force && new && authored(rf, &v) {
                continue;
            }
            if shadow.take(rf.0, &v) || force {
                changes.push(Change { reference: rf.0, value: v });
            }
        }
    };
    for &rf in area {
        consider(rf, forced.contains(&rf.0));
    }
    let named: BTreeSet<u32> = area.iter().map(|r| r.0).collect();
    for &f in forced.iter().filter(|f| !named.contains(f)) {
        consider(FormId(f), true);
    }
    changes
}

/// One reference's digest, as host and guest both take it. Where a made reference (a thrown
/// mine, a dropped item) lies is not compared: every game's physics lets it settle on its
/// own floor, so a guest's mine rests a little off the host's, and a digest that held the
/// place made the host send it again every round, the guest's physics moving it back each
/// time [design]. What it is, and whether it is gone, still count.
fn digest_of_ref(rf: FormId, values: &[Value]) -> u32 {
    if !rf.is_dynamic() {
        return repl::digest_of(values);
    }
    let kept: Vec<Value> = values
        .iter()
        .filter(|v| !matches!(v, Value::Place { .. }))
        .map(|v| match v {
            Value::Exists { base, cell, .. } => Value::Exists { base: *base, cell: *cell, pos: [0.0; 3], rot: [0.0; 3] },
            Value::Item { base, count, cell, data, .. } => Value::Item { base: *base, count: *count, cell: *cell, data: *data, pos: [0.0; 3], rot: [0.0; 3] },
            v => v.clone(),
        })
        .collect();
    repl::digest_of(&kept)
}

/// The references of a guest's digest (`refs`: reference, digest) it holds unlike the
/// host, with the host's values: not one the host sent it within [`SETTLE`] (in flight),
/// nor one the host has no values for.
fn out_of_step(refs: &[(u32, u32)], sent_at: &HashMap<u32, f32>, now: f32, values: impl Fn(FormId) -> Option<Vec<Value>>) -> Vec<(u32, Vec<Value>)> {
    refs.iter()
        .filter(|(reference, _)| !sent_at.get(reference).is_some_and(|&t| now - t < SETTLE))
        .filter_map(|&(reference, theirs)| values(FormId(reference)).filter(|mine| digest_of_ref(FormId(reference), mine) != theirs).map(|mine| (reference, mine)))
        .collect()
}

/// How long a guest's first digest round lasts after its first item (seconds): every
/// item of one digest goes in one burst, so this is well under [`DIGEST_EVERY`].
const START_ROUND: f32 = 1.0;
/// References kept at most per guest from a first digest, to send past the resend cap.
const START_BACKLOG_MAX: usize = 4096;

/// One of a guest's digest items, as the host judges it: what the guest holds unlike the
/// host's world goes to it again (corrections in its first digest round, desyncs after),
/// at most [`checks::FORCED_PER_SECOND`] a second. The excess of a first round waits in
/// `start_backlog` (an honest guest's save may differ in many places); the excess of any
/// other digest is a bad message.
fn host_digest(r: &mut Repl, host_checks: &mut checks::HostChecks, id: u8, d: &Digest, now: f32, values: impl Fn(FormId) -> Option<Vec<Value>>, name: impl Fn(u32) -> String) {
    if r.starting.remove(&id) {
        r.start_round.insert(id, now + START_ROUND);
    }
    let starting = r.start_round.get(&id).is_some_and(|&end| now < end);
    let sent_at = r.sent_at.entry(id).or_default();
    let found = out_of_step(&d.refs, sent_at, now, &values);
    let mut found = found.into_iter();
    while let Some((reference, mine)) = found.next() {
        // A digest naming every reference is no flood.
        if !host_checks.force(id, now) {
            if starting {
                let q = r.start_backlog.entry(id).or_default();
                for rf in std::iter::once(reference).chain(found.by_ref().map(|(rf, _)| rf)) {
                    if q.len() < START_BACKLOG_MAX {
                        q.push_back(rf);
                    }
                }
            } else {
                super::refused_by(host_checks, id, checks::why::DIGEST_RESENDS, now);
            }
            break;
        }
        force_ref(r, id, reference, &mine, starting, &name);
    }
}

/// Send `reference` again to guest `id` (`mine`: the host's values for it).
fn force_ref(r: &mut Repl, id: u8, reference: u32, mine: &[Value], starting: bool, name: &impl Fn(u32) -> String) {
    let rf = FormId(reference);
    let name = name(reference);
    let shadow = r.shadows.entry(id).or_default();
    if starting {
        r.start_fixes += 1;
        info!("replication: player {}'s own game holds {name} {rf} unlike the host: sent", id + 1);
    } else {
        r.desyncs += 1;
        let what: Vec<String> = mine.iter().filter(|v| !shadow.of(reference).any(|s| s == *v)).map(|v| format!("{v:?}")).collect();
        info!("replication desync: player {} holds {name} {rf} unlike the host ({}): sent again", id + 1, if what.is_empty() { "its own change".to_string() } else { what.join(", ") });
    }
    shadow.forget(reference);
    r.forced.entry(id).or_default().insert(reference);
}

/// Send what a first digest round left over, as the cap allows each second.
fn drain_start_backlog(r: &mut Repl, host_checks: &mut checks::HostChecks, now: f32, values: impl Fn(FormId) -> Option<Vec<Value>>, name: impl Fn(u32) -> String) {
    let ids: Vec<u8> = r.start_backlog.keys().copied().collect();
    for id in ids {
        while let Some(&reference) = r.start_backlog.get(&id).and_then(|q| q.front()) {
            if !host_checks.force(id, now) {
                break;
            }
            r.start_backlog.get_mut(&id).and_then(|q| q.pop_front());
            // The host's values now, not those of the round: what has not changed since
            // the guest's last word is already in step.
            if let Some(mine) = values(FormId(reference)) {
                force_ref(r, id, reference, &mine, true, &name);
            }
        }
        if r.start_backlog.get(&id).is_some_and(|q| q.is_empty()) {
            r.start_backlog.remove(&id);
        }
    }
}

/// The host's side and the guest's, each frame (module notes).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(super) fn replicate(
    mut commands: Commands,
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    (mut sim, mut script, actor_world, mut residents): (Option<ResMut<nvf_play::sim::SimState>>, Option<ResMut<nvf_play::script::ScriptState>>, Option<Res<ActorWorld>>, Option<ResMut<Residents>>),
    loc: Option<Res<Location>>,
    player: Option<Res<Player>>,
    (grab, mut phys, mut repose, mut changed): (Option<Res<nvf_play::grab::GrabState>>, Option<ResMut<nvf_play::phys::PhysState>>, MessageWriter<nvf_play::RefRepose>, MessageWriter<nvf_play::RefChanged>),
    (solo, nav): (Option<Res<nvf_play::save::SoloBase>>, Option<Res<crate::nav::NavState>>),
) {
    let started = Instant::now();
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    let Some(link) = coop.link.as_ref() else {
        if let Some(s) = sim.as_deref_mut() {
            s.world.set_tracking(false);
        }
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.coop_effects = None;
        }
        // The link is gone with pickups still waiting for the host: nothing will answer
        // them, the units go back in the inventory before the state is dropped.
        if let Some(s) = sim.as_deref_mut().filter(|_| !coop.repl.held.is_empty()) {
            return_held(s, &mut coop.repl);
        }
        if !coop.repl.shadows.is_empty() || !coop.repl.slow.is_empty() || !coop.repl.held.is_empty() {
            coop.repl = Repl::default();
        }
        if let Some(p) = phys.as_deref_mut().filter(|p| !p.follow_only.is_empty()) {
            p.follow_only.clear();
        }
        if solo_perf() {
            perf_line(coop, now);
        }
        return;
    };
    let host = link.is_host();
    let Some(sim) = sim.as_deref_mut() else { return };
    // What this game's physics carries goes to the other players: a guest's to the host,
    // the host's to every guest.
    send_carry(coop, &sim.world, grab.as_deref(), phys.as_deref(), now);
    let moved = if host {
        host_side(coop, sim, script.as_deref_mut(), (actor_world.as_deref(), nav.as_deref().map(|n| n.graph.as_ref())), phys.as_deref(), now)
    } else if solo.is_none() {
        // Not before this game is kept as the guest's own (`nvf_play::save::SoloBase`,
        // coop.rs module notes): what the host's stream changes here (an NPC dressed as the
        // host has it, `World::wear_as`) would be kept in it, and every save this guest
        // makes is that game. An NPC the host had dead and searched was undressed here
        // (`wear_as` with no items) before the game was kept, and stood in his underwear
        // when that save was loaded solo [observed: buckallobill, in game, FNV 1.4.0.525]. The stream waits in the inbox meanwhile.
        if !coop.repl.held_for_solo && !coop.repl.inbox.is_empty() {
            coop.repl.held_for_solo = true;
            info!("replication: the host's stream waits until this game is kept as the guest's own");
        }
        Vec::new()
    } else {
        if std::mem::take(&mut coop.repl.held_for_solo) {
            info!("replication: this game is kept as the guest's own; the host's stream ({} messages waiting) is applied", coop.repl.inbox.len());
        }
        guest_side(&mut commands, coop, sim, script.as_deref_mut(), residents.as_deref_mut(), (loc.as_deref(), player.as_deref(), phys.as_deref()), now)
    };
    // The guests the checks refused here are marked on the link.
    super::note_bad(coop);
    // A guest's copies of the objects the host's world moves follow the host: this
    // game's physics does not write them back (`PhysState::follow_only`), or its own
    // simulation of a rolling object would differ from the host's and the desync
    // detector would send it again every digest [observed: buckallobill, in game, FNV 1.4.0.525]. What this guest
    // carries is its own until it is put down.
    if let Some(p) = phys.as_deref_mut() {
        if host {
            if !p.follow_only.is_empty() {
                p.follow_only.clear();
            }
        } else {
            p.follow_only.extend(moved.iter().copied());
            if let Some((id, _)) = coop.repl.carrying {
                p.follow_only.remove(&id);
            }
        }
    }
    for id in moved {
        repose.write(nvf_play::RefRepose { form_id: id });
    }
    // The host's enables and disables of what is not an actor (the actors' drawing
    // follows their flags itself): a wreck disabled on the host stayed drawn on a
    // guest whose world had it disabled otherwise [observed: buckallobill, in game, FNV 1.4.0.525].
    // Their enable children with them (bottles that follow a marker: the stream enabled
    // the marker, the bottles were drawn with no collision body, and a guest's shots went
    // through them [observed: buckallobill, in game, FNV 1.4.0.525]).
    let refreshed = std::mem::take(&mut coop.repl.refreshed);
    if !refreshed.is_empty() {
        for r in super::with_enable_children(sim.refs, refreshed.into_iter().map(FormId).collect()) {
            changed.write(nvf_play::RefChanged::new(r.0));
        }
    }
    let ms = started.elapsed().as_secs_f32() * 1000.0;
    coop.repl.perf.add_spent(ms);
    perf_line(coop, now);
}

/// A guest: the pose of the object its physics moves goes to the host while held, and
/// after it lets go until the body sleeps (a throw, a drop), so the host's game moves its
/// own copy (the host is the world's authority; nothing else tells it).
fn send_carry(coop: &mut Coop, world: &fnv_sim::World, grab: Option<&nvf_play::grab::GrabState>, phys: Option<&nvf_play::phys::PhysState>, now: f32) {
    let (Some(link), Some(phys)) = (coop.link.as_ref(), phys) else { return };
    let r = &mut coop.repl;
    let held = grab.and_then(|g| g.held.as_ref()).and_then(|h| match h.on {
        fnv_phys::GripOn::Ref(id) => Some(id),
        fnv_phys::GripOn::Ragdoll(_) => None,
    });
    match (held, r.carrying) {
        (Some(id), Some((was, _))) if id == was => r.carrying = Some((id, None)),
        (Some(id), _) => {
            info!("replication: carrying {id:#010X}: its pose goes to the other players");
            r.carrying = Some((id, None));
        }
        (None, Some((id, None))) => r.carrying = Some((id, Some(now))),
        _ => {}
    }
    let Some((id, let_go)) = r.carrying else { return };
    if local_clone_ref(world, id) {
        r.carrying = None;
        return;
    }
    if now - r.last_carry < CARRY_EVERY {
        return;
    }
    r.last_carry = now;
    let Some((pos, rot, sleeping)) = phys.ref_pose_now(id) else {
        r.carrying = None;
        return;
    };
    let done = let_go.is_some_and(|t| sleeping || now - t >= CARRY_FALL_MAX);
    // A full stream refuses it; the stream starts again and resends the whole state.
    let _ = link.send_reliable(None, repl::pack_carry(&repl::Carry { reference: id, pos, rot, done }));
    r.carries_sent += 1;
    if done {
        info!("replication: {id:#010X} at rest at {pos:?}: its last pose went to the other players");
        r.carrying = None;
    }
}

/// The host's side; the references a guest's carry moved (their collision follows).
fn host_side(coop: &mut Coop, sim: &mut nvf_play::sim::SimState, mut script: Option<&mut nvf_play::script::ScriptState>, (aw, nav): (Option<&ActorWorld>, Option<&fnv_nav::NavGraph>), phys: Option<&nvf_play::phys::PhysState>, now: f32) -> Vec<u32> {
    let mut moved = Vec::new();
    let Some(link) = coop.link.as_ref() else { return moved };
    let r = &mut coop.repl;
    let shared_items = r.shared_items;
    // Drop and pickup answers a full stream refused go first, in order.
    r.loose_out.flush(|to, item| link.send_reliable(to, item));
    let host_checks = &mut coop.checks;
    let guests: Vec<(u8, Place, [f32; 3], f32)> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| p.samples.back().map(|(_, s)| (id, s.place, s.feet, s.yaw))).collect();
    r.actor_area.retain(|id, _| guests.iter().any(|g| g.0 == *id));
    // For a script's move of the host: where each guest is, or is going.
    for g in &guests {
        if r.summoned.get(&g.0).is_some_and(|(_, summon)| has_arrived(summon, g.1, g.2)) {
            r.summon_arrived.insert(g.0);
        }
    }
    let settled = settled_guests(&guests, &r.summoned, &r.summon_arrived, now);
    let game = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    if guests.is_empty() {
        sim.world.set_tracking(false);
        r.dirty.clear();
        r.blasts.clear();
        r.blasts_in.clear();
        r.impacts.clear();
        r.impacts_in.clear();
        r.traps_in.clear();
        r.shots.clear();
        r.npc_acts.clear();
        r.npc_states.clear();
        r.states_sent.clear();
        if let Some(g) = game {
            g.coop_effects = None;
            g.coop_notices.clear();
        }
        return moved;
    }
    sim.world.set_tracking(true);
    // Each guest's actor in this world, for the perks it told and the messages and sounds
    // that are its alone.
    let actors_of: HashMap<u8, FormId> = coop.peers.iter().filter_map(|(&id, p)| Some((id, p.actor?))).collect();
    // The script effects the host's scripts asked for go to every guest (§7, phase 4).
    let mut summons: Vec<(Effect, Vec<u8>)> = Vec::new();
    if let Some(g) = game {
        let asked = std::mem::take(g.coop_effects.get_or_insert_with(Vec::new));
        let mut effects: Vec<Effect> = asked
            .into_iter()
            .filter_map(|e| match e {
                fnv_game::sound::CoopEffect::Sound { sound, at } => Some(Effect::Sound { sound: sound.0, at_ref: at.0, pos: [0.0; 3] }),
                fnv_game::sound::CoopEffect::Music(m) => Some(Effect::Music { music: m.0 }),
                fnv_game::sound::CoopEffect::Anim { on, group, flag } => Some(Effect::Anim { on: on.0, group, flag: flag.clamp(0, 2) as u8, settled: false }),
                fnv_game::sound::CoopEffect::AnimReset(on) => Some(Effect::AnimReset { on: on.0 }),
                fnv_game::sound::CoopEffect::PlayerMoved => {
                    // Where the script put the host's player.
                    let s = sim.world.peek(FormId::PLAYER_REF)?;
                    let cell = s.cell?;
                    let summon = match sim.world.placed.world_of(cell) {
                        Some(w) => Effect::Summon { interior: 0, world: w.0, pos: s.pos, yaw: s.rot[2] },
                        None => Effect::Summon { interior: cell.0, world: 0, pos: s.pos, yaw: s.rot[2] },
                    };
                    // A script that moves the host again and again to the same spot (14
                    // moves in a second) is one trip for the guests: one summon, one
                    // loading screen.
                    if !r.summoned.is_empty() && r.summoned.values().all(|(at, last)| now - at < SUMMON_SAME && same_summon(last, &summon)) {
                        return None;
                    }
                    if r.left_behind.as_ref().is_some_and(|(at, last)| again(now - at, last, &summon)) {
                        return None;
                    }
                    // Only the guests within sight of where the host stood go along
                    // [design: a cutscene pulls in the players within sight], and those
                    // out of sight with no walkable way to where the host went (#5364:
                    // Ramos's MoveTo into Hidden Valley's inner bunker, whose only door
                    // needs a key no player can get, left a guest outside for good).
                    let (mut near, far) = near_guests(r.host_was, &settled);
                    let to = fnv_nav::Place {
                        space: match sim.world.placed.world_of(cell) {
                            Some(w) => fnv_nav::Space::World(w.0),
                            None => fnv_nav::Space::Interior(cell.0),
                        },
                        pos: s.pos,
                    };
                    // Only a guest the host left behind in its own place can be stranded by
                    // this move: one elsewhere in the world was never with the host, and a
                    // locked door on the way to the new spot is no reason to pull it.
                    let (with_host, mut elsewhere) = left_with_host(r.host_was, far, &settled);
                    let (stranded, far): (Vec<u8>, Vec<u8>) = with_host.into_iter().partition(|id| {
                        nav.zip(settled.iter().find(|g| g.0 == *id)).is_some_and(|(graph, g)| no_way(graph, &sim.world, nav_place(g.1, g.2), to))
                    });
                    let names = |ids: &[u8]| ids.iter().map(|i| format!("player {}", i + 1)).collect::<Vec<_>>().join(", ");
                    info!(
                        "replication: a script moved the host to {cell} {:?}: {} go with it{}{}",
                        s.pos,
                        if near.is_empty() { "no guest within sight".to_string() } else { names(&near) },
                        if stranded.is_empty() { String::new() } else { format!("; {} out of sight with no walkable way there, taken along too", names(&stranded)) },
                        if far.is_empty() { String::new() } else { format!("; {} too far, left where they are", names(&far)) }
                    );
                    let mut far = far;
                    far.append(&mut elsewhere);
                    near.extend(stranded);
                    r.left_behind = near.is_empty().then(|| (now, summon.clone()));
                    if !near.is_empty() {
                        summons.push((summon, near));
                    }
                    None
                }
            })
            .collect();
        // The lobby's rules: when they change, and again for a stream started anew.
        if r.rules_sent != Some(coop.friendly_fire) {
            r.rules_sent = Some(coop.friendly_fire);
            info!("replication: the rules go to the guests: friendly fire {}", if coop.friendly_fire { "on" } else { "off" });
            effects.push(Effect::Rules { friendly_fire: coop.friendly_fire });
        }
        if !coop.friendly_fire && (r.hit_companions_sent.is_none() || now - r.hit_companions_at >= 0.5 || now < r.hit_companions_at) {
            r.hit_companions_at = now;
            let companions: BTreeSet<_> = g.teammates().into_iter()
                .chain(g.coop_party.links().map(|(a, _)| a))
                .chain(g.extra.keys().copied())
                .filter(|&a| a.0 != 0 && !g.is_coop_player(a) && g.is_coop_companion(a))
                .collect();
            if r.hit_companions_sent.as_ref() != Some(&companions) {
                effects.push(Effect::HitCompanion { actor: 0, last: companions.is_empty() });
                effects.extend(companions.iter().map(|a| Effect::HitCompanion { actor: a.0, last: Some(a) == companions.last() }));
                r.hit_companions_sent = Some(companions);
            }
        } else if coop.friendly_fire {
            r.hit_companions_sent = None;
        }
        if r.games_sent != Some(coop.extra_games) {
            r.games_sent = Some(coop.extra_games);
            info!("replication: the extra games go to the guests: {}", if coop.extra_games { "on" } else { "off" });
            effects.push(Effect::Games { extra: coop.extra_games });
        }
        // The lobby settings (every row by key: a new row needs no new message).
        if !coop.lobby_rows.is_empty() && r.lobby_sent.as_ref() != Some(&coop.lobby_rows) {
            r.lobby_sent = Some(coop.lobby_rows.clone());
            info!("replication: the lobby settings go to the guests: {} row(s)", coop.lobby_rows.len());
            effects.push(Effect::Lobby { rows: coop.lobby_rows.clone() });
        }
        // Shared faction standing: the host's real reputations, for the guests' Pip-Boys.
        let standing = standing_of(g);
        if r.standing_sent.as_ref() != Some(&standing) {
            if r.standing_sent.as_ref().is_none_or(|(was, _)| *was != standing.0) {
                info!("replication: shared faction standing goes to the guests: {}", if standing.0 { "on" } else { "off" });
            }
            effects.push(Effect::Standing { shared: standing.0, reps: standing.1.clone() });
            r.standing_sent = Some(standing);
        }
        // The body parts gone on the host.
        effects.append(&mut r.dismembered);
        if !effects.is_empty() {
            r.effects_sent += effects.len() as u64;
            for item in repl::pack_effects(&effects, ITEM) {
                // A full stream refuses it; the stream starts again and resends the whole state.
                let _ = link.send_reliable(None, item);
            }
        }
        // A guest whose stream started again: what the host's scripts last asked each
        // reference to play, shown on its copy as a draw shows it.
        let asked: Vec<Effect> = if r.anims_for.is_empty() {
            Vec::new()
        } else {
            g.anims.asked_all().iter().map(|(on, (group, _))| Effect::Anim { on: on.0, group: *group, flag: 0, settled: true }).collect()
        };
        for id in std::mem::take(&mut r.anims_for) {
            if asked.is_empty() {
                info!("replication: player {} is told the 0 animation groups the host's scripts last asked (none asked yet)", id + 1);
            } else {
                info!("replication: player {} is told the {} animation groups the host's scripts last asked", id + 1, asked.len());
                r.effects_sent += asked.len() as u64;
                for item in repl::pack_effects(&asked, ITEM) {
                    // A full stream refuses it; the stream starts again and resends the whole state.
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
        // What the host's scripts showed or played for one player alone (a trigger that
        // player walked into) goes to that player.
        for n in g.take_coop_notices() {
            let (to, effect) = match n {
                fnv_game::coop::CoopNotice::Shown { to, message } => (to, Effect::Shown { message: message.0 }),
                fnv_game::coop::CoopNotice::Heard { to, sound, system } => (to, Effect::Heard { sound: sound.0, system }),
            };
            let Some((&id, _)) = actors_of.iter().find(|(_, a)| **a == to) else { continue };
            info!("replication: player {} is shown or played a thing a script asked for it alone: {effect:?}", id + 1);
            r.effects_sent += 1;
            for item in repl::pack_effects(std::slice::from_ref(&effect), ITEM) {
                let _ = link.send_reliable(Some(id), item);
            }
        }
        // The perks each guest's game told, once its actor is in this world.
        let told: Vec<u8> = r.perks_in.keys().copied().filter(|id| actors_of.contains_key(id)).collect();
        for id in told {
            if let Some(list) = r.perks_in.remove(&id) {
                let n = g.set_coop_perks(actors_of[&id], &list);
                info!("replication: player {} holds {n} perks and traits the host knows", id + 1);
            }
        }
        // A guest that left before its actor was made takes its perks with it.
        r.perks_in.retain(|id, _| coop.peers.contains_key(id));
        for (summon, to) in summons {
            r.effects_sent += 1;
            for &id in &to {
                r.summoned.insert(id, (now, summon.clone()));
                r.summon_arrived.remove(&id);
            }
            for id in to {
                for item in repl::pack_effects(std::slice::from_ref(&summon), ITEM) {
                    // A full stream refuses it; the stream starts again and resends the whole state.
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
    }
    r.host_was = sim.world.peek(FormId::PLAYER_REF).and_then(|s| {
        let c = s.cell?;
        Some((match sim.world.placed.world_of(c) {
            Some(w) => Place::Exterior(w.0),
            None => Place::Interior(c.0),
        }, s.pos))
    });
    drain_start_backlog(r, host_checks, now, |rf| world_values(&sim.world, rf, shared_items), |rf| sim.ref_name(None, rf).as_deref().unwrap_or("?").to_string());
    for e in std::mem::take(&mut r.inbox) {
        match e {
            Event::RelReset { id } => {
                r.rules_sent = None;
                r.hit_companions_sent = None;
                r.games_sent = None;
                r.loot.stream_restarted(id);
                r.lobby_sent = None;
                r.standing_sent = None;
                if !r.anims_for.contains(&id) {
                    r.anims_for.push(id);
                }
                r.shadows.remove(&id);
                r.sent_at.remove(&id);
                r.poses.remove(&id);
                r.states_sent.remove(&id);
                r.starting.insert(id);
                r.start_round.remove(&id);
                r.start_backlog.remove(&id);
                info!("replication: player {} starts again: the whole area goes to it", id + 1);
            }
            Event::Reliable { id, item } => {
                let guest = guests.iter().find(|g| g.0 == id).map(|&(_, place, feet, _)| checks::Guest { space: super::space_of(place), feet });
                if let Some(c) = repl::unpack_carry(&item) {
                    if local_clone_ref(&sim.world, c.reference) {
                        continue;
                    }
                    // Checked first (`checks::carry`): a loaded loose object in the
                    // guest's space, moved a step at a time.
                    let verdict = match &guest {
                        Some(g) => checks::carry(&checks::SimWorld { sim, combat: None, phys }, g, &c, host_checks.last_carry(id, c.reference, now)),
                        None => Err(checks::why::CARRY_TARGET),
                    };
                    if let Err(why) = verdict {
                        super::refused_by(host_checks, id, why, now);
                        continue;
                    }
                    host_checks.note_carry(id, c.reference, c.pos, c.done, now);
                    // A guest carries this object: the host's copy goes where the guest
                    // has it; the other guests get it by the change log (the write
                    // touches it); the carrier is not sent its own move back.
                    let rf = FormId(c.reference);
                    let Ok(s) = sim.world.get(rf) else { continue };
                    s.pos = c.pos;
                    s.rot = c.rot;
                    if !moved.contains(&c.reference) {
                        moved.push(c.reference);
                    }
                    r.carries_heard += 1;
                    if c.done {
                        info!("replication: player {} put {} {rf} down at {:?}", id + 1, sim.ref_name(None, rf.0).as_deref().unwrap_or("?"), c.pos);
                    }
                    if let Some(values) = world_values(&sim.world, rf, shared_items) {
                        let shadow = r.shadows.entry(id).or_default();
                        for v in values.iter().filter(|v| v.comp() == comp::PLACE) {
                            shadow.take(rf.0, v);
                        }
                    }
                } else if let Some(l) = repl::unpack_loose(&item) {
                    host_loose(link, r, (host_checks, guest.as_ref(), phys), sim, id, l, now);
                } else if let Some(l) = nvf_coop::loot::unpack_loot(&item) {
                    // Shared loot (`super::loot::tick` decides it after the checks there).
                    r.loot_in.push((id, l));
                } else if let Some(t) = repl::unpack_trap(&item) {
                    if let repl::Trap::Disarm { reference, pick_up } = t {
                        // Concurrent requests / repeated input for an already spent mine are benign.
                        if is_mine_ref(&sim.world, FormId(reference)) && !live_mine(&sim.world, FormId(reference)) {
                            continue;
                        }
                        match host_disarms(sim, &mut r.refreshed, guest.as_ref(), FormId(reference), pick_up, |answer| link.send_reliable(Some(id), repl::pack_trap(&answer))) {
                            Ok(()) => info!("replication: player {} disarmed {reference:#010X}: gone for every player", id + 1),
                            Err(why) => super::refused_by(host_checks, id, why, now),
                        }
                        continue;
                    }
                    // A guest's thrown mine or skills: the game side checks and acts
                    // (`super::traps::traps`).
                    r.traps_in.push((id, t, guest));
                } else if let Some(b) = repl::unpack_blast(&item) {
                    // A guest's explosion: it goes to the other guests in sight of it and
                    // shows here when the host is (its damage came as hits).
                    let from = guests.iter().find(|g| g.0 == id).map(|g| g.1);
                    if from.zip(r.host_was).is_some_and(|(at, (here, feet))| at == here && near_blast(&b, feet)) {
                        r.blasts_in.push(b);
                    }
                    r.blasts.push((Some(id), None, b));
                } else if let Some(i) = repl::unpack_impact(&item) {
                    // A guest's impact: as its explosion, to the other guests in sight of
                    // it, and shown here when the host is (its damage came as hits).
                    let from = guests.iter().find(|g| g.0 == id).map(|g| g.1);
                    if from.zip(r.host_was).is_some_and(|(at, (here, feet))| at == here && near_point(i.pos, feet)) {
                        r.impacts_in.push(i);
                    }
                    r.impacts.push((Some(id), i));
                } else if let Some(perks) = repl::unpack_perks(&item) {
                    // The perks and traits of a guest's character: the newest list is the
                    // guest's (its actor takes them once it is in this world).
                    r.perks_in.insert(id, perks);
                } else if let Some(effects) = repl::unpack_effects(&item) {
                    // A guest behind its syncing screen: its whole area again,
                    // at a sweep now, and then the answer.
                    for e in effects {
                        if let Effect::Sync { serial, done: false } = e {
                            if serial == 0 {
                                // A guest has finished travel without a syncing screen.
                                r.poses.remove(&id);
                                continue;
                            }
                            info!("replication: player {} asks to be synced ({serial}): its whole area goes again", id + 1);
                            r.shadows.remove(&id);
                            r.sent_at.remove(&id);
                            r.poses.remove(&id);
                            r.sync_asked.retain(|(g, _)| *g != id);
                            r.sync_asked.push((id, serial));
                            r.last_sweep = f32::MIN;
                        }
                    }
                } else if let Some(d) = repl::unpack_digest(&item) {
                    host_digest(r, host_checks, id, &d, now, |rf| world_values(&sim.world, rf, shared_items), |rf| sim.ref_name(None, rf).as_deref().unwrap_or("?").to_string());
                }
            }
            _ => {}
        }
    }
    // The explosions of this game and of the guests, to the other guests in sight of them.
    for (from, by, b) in std::mem::take(&mut r.blasts) {
        let at = blast_place(from, by, r.host_was.map(|(p, _)| p), &guests);
        let to = blast_audience(&b, from, at, &guests);
        if to.is_empty() {
            continue;
        }
        info!("replication: an explosion {:#010X} {} goes to {} guest(s)", b.explosion, from.map_or("here".to_string(), |f| format!("of player {}", f + 1)), to.len());
        let item = repl::pack_blast(&b);
        r.effects_sent += to.len() as u64;
        for id in to {
            // A full stream refuses it; the guest misses a flash, not the world.
            let _ = link.send_reliable(Some(id), item.clone());
        }
    }
    // The impacts of this game and of the guests, the same way.
    for (from, i) in std::mem::take(&mut r.impacts) {
        let at = blast_place(from, None, r.host_was.map(|(p, _)| p), &guests);
        let to = impact_audience(i.pos, from, at, &guests);
        if to.is_empty() {
            continue;
        }
        let item = repl::pack_impact(&i);
        r.effects_sent += to.len() as u64;
        for id in to {
            let _ = link.send_reliable(Some(id), item.clone());
        }
    }
    // The shots of this game that left, to the guests in sight of them (their flights are
    // drawn there for show; the damage is this world's).
    let shot_at = r.host_was.map(|(p, _)| p);
    for shot in std::mem::take(&mut r.shots) {
        let to = shot_audience(&shot, shot_at, &guests);
        if to.is_empty() {
            continue;
        }
        let item = repl::pack_shot(&shot);
        r.effects_sent += to.len() as u64;
        for id in to {
            // A full stream refuses it; the guest misses a stretch of flame, not the world.
            let _ = link.send_reliable(Some(id), item.clone());
        }
    }
    if now - r.last_tick < TICK {
        return moved;
    }
    r.last_tick = now;
    r.dirty.extend(sim.world.take_touched());
    let sweep = now - r.last_sweep >= SWEEP;
    if sweep {
        r.last_sweep = now;
    }
    note_attacks(&mut r.attack_seen, &r.host_npcs, now);
    let dead = |x: FormId| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(x));
    // What the host's game has destroyed (`SetDestroyed`, a destruction stage): the guests
    // must refuse it too (module notes).
    let destroyed = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| shared_destroyed(&sim.world, rt.game.destroyed_refs())).unwrap_or_default();
    let npc_acts = std::mem::take(&mut r.npc_acts);
    let rolls = aw.and_then(|w| w.rolls.lock().ok().map(|m| m.clone())).unwrap_or_default();
    let children = super::enable_children(sim.world.placed);
    for &(id, place, feet, yaw) in &guests {
        r.refresh_actor_area(id, place, feet);
        let shadow = r.shadows.entry(id).or_default();
        let mut forced = r.forced.remove(&id).unwrap_or_default();
        let held = r.health_held.entry(id).or_default();
        let sent = r.poses.entry(id).or_default();
        let mut scoped = Vec::new();
        for n in &r.host_npcs {
            if is_clone_alias(FormId(n.base)) {
                continue;
            }
            if actor_in_area(n.space, n.feet, place, feet) {
                if sent.get(&n.reference).is_none_or(|s| s.left.is_some()) {
                    sent.remove(&n.reference);
                    forced.insert(n.reference);
                }
                scoped.push((n, None));
            } else if let Some(s) = sent.get(&n.reference) {
                // Repeat a departure briefly so a dropped pose cannot leave it at the door.
                scoped.push((n, Some(s.left.unwrap_or(now))));
            }
        }
        let area: Vec<FormId> = if sweep {
            let refs: Vec<FormId> = sim.world.changed().map(|(k, _)| k).filter(|&k| k != FormId::PLAYER_REF && in_area_or_enabling(&sim.world, &children, k, place, feet)).collect();
            r.interest.insert(id, refs.len());
            refs
        } else {
            r.dirty.iter().copied().filter(|&k| k != FormId::PLAYER_REF && in_area_or_enabling(&sim.world, &children, k, place, feet)).collect()
        };
        let mut changes = guest_changes(shadow, &area, &forced, |rf| world_values(&sim.world, rf, shared_items), |rf, v| is_authored(&sim.world, rf, v));
        changes.extend(destroyed_changes(shadow, &destroyed));
        // Life and Anim each tick, Look on a sweep or on entry.
        for &(n, _) in &scoped {
            let rf = FormId(n.reference);
            let mut vals = vec![Value::Life { dead: n.has(npc_flag::DEAD) || dead(rf) }, Value::Anim { furniture: n.furniture, weapon: n.weapon, hostile: n.hostile, space: n.space }];
            // Its Health, while it is hurt, with whether it fights this guest's player.
            let stand_in = coop.peers.get(&id).and_then(|p| p.actor);
            if let Some(h) = health_value(r.host_vitals.get(&n.reference), stand_in, shadow.of(n.reference).find(|s| s.comp() == comp::HEALTH), health_resend(forced.contains(&n.reference), shadow, n.reference, held.contains(&n.reference))) {
                if matches!(h, Value::Health { full, .. } if full > 0.0) {
                    held.insert(n.reference);
                } else {
                    held.remove(&n.reference);
                }
                vals.push(h);
            }
            if sweep || forced.contains(&n.reference) || shadow.of(n.reference).all(|s| s.comp() != comp::LOOK) {
                let worn = sim.world.equipment(rf).unwrap_or_default().into_iter().filter(|&w| !is_clone_alias(w)).map(|w| w.0).collect();
                let level = aw.map_or(fnv_sim::zones::LevelAt::plain(0), |w| w.level(n.reference));
                vals.push(Value::Look { base: n.base, level: level.level, all_levels: level.all_levels, rolls: rolls.get(&n.reference).copied().unwrap_or(0).min(127) as u8, worn });
            }
            // Its body as it lies at rest here ([`corpses_out`]).
            if let Some(p) = r.host_rest.get(&n.reference) {
                vals.push(p.clone());
            }
            for v in vals {
                if shadow.take(n.reference, &v) || forced.contains(&n.reference) {
                    changes.push(Change { reference: n.reference, value: v });
                }
            }
        }
        // A hurt actor the host no longer draws: the guest forgets its Health.
        let drawn: HashSet<u32> = r.host_npcs.iter().map(|n| n.reference).collect();
        for (reference, v) in gone_health(shadow, &drawn) {
            if shadow.take(reference, &v) {
                changes.push(Change { reference, value: v });
            }
        }
        if !changes.is_empty() {
            let sent_at = r.sent_at.entry(id).or_default();
            sent_at.retain(|_, t| now - *t < SETTLE);
            for c in &changes {
                sent_at.insert(c.reference, now);
            }
            *r.changes_sent.entry(id).or_default() += changes.len() as u64;
            for item in repl::pack_changes(&changes, ITEM) {
                // A full stream refuses it; the stream starts again and resends the whole state.
                let _ = link.send_reliable(Some(id), item);
            }
        }
        // The syncing screen's answer, after the sweep's changes on the same stream.
        if sweep {
            if let Some(i) = r.sync_asked.iter().position(|(g, _)| *g == id) {
                let (_, serial) = r.sync_asked.remove(i);
                info!("replication: player {} is synced ({serial}): {} changes of its area sent before the answer", id + 1, changes.len());
                for item in repl::pack_effects(&[Effect::Sync { serial, done: true }], ITEM) {
                    // A full stream refuses it; the stream starts again and resends the whole state.
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
        // What they did goes before the poses that count it.
        let near: HashSet<u32> = scoped.iter().filter(|(_, left)| left.is_none()).map(|(n, _)| n.reference).collect();
        // The players' stand-ins' (their hit reactions) go to every guest but its own.
        let for_it = |a: &nvf_coop::acts::Act| match a.who {
            nvf_coop::acts::Who::Npc(n) => near.contains(&n),
            nvf_coop::acts::Who::Player(p) => p != id,
        };
        let mut done: Vec<_> = npc_acts.iter().copied().filter(for_it).collect();
        // How they move, when that changed and while it lasts.
        let states_sent = r.states_sent.entry(id).or_default();
        for act in r.npc_states.iter().filter(|a| for_it(a)) {
            let key = (act.who, act.what.tag());
            let mut was = states_sent.get(&key).copied();
            if acts::StateSent::due(&mut was, act, now) {
                done.push(*act);
            }
            if let Some(was) = was {
                states_sent.insert(key, was);
            }
        }
        if !done.is_empty() {
            link.send_npc_acts(id, &done);
        }
        // The compact actor stream.
        let mut poses = Vec::new();
        let eye = [feet[0], feet[1], feet[2] + 120.0];
        for (n, left) in scoped {
            let fights = fighting(&r.attack_seen, n, now);
            let pose = ActorPose { reference: n.reference, feet: n.feet, heading: n.heading, pitch: n.pitch, flags: n.flags, attacks: n.attacks, blocks: n.blocks }.quantised();
            let d = (n.feet[0] - feet[0]).hypot(n.feet[1] - feet[1]);
            let hz = repl::pose_hz_for(d, repl::in_view(eye, yaw, n.feet), fights);
            let go = match sent.get(&n.reference) {
                None => true,
                Some(s) => {
                    let age = now - s.at;
                    (left.is_some() && s.left.is_none()) || (age + 1e-3 >= 1.0 / hz && s.pose != pose) || age + 1e-3 >= sent_again(fights && left.is_none(), d)
                }
            };
            if go {
                sent.insert(n.reference, SentActor { at: now, pose, left });
                poses.push(pose);
                if super::traced(n.reference) && r.pose_traced_at.get(&n.reference).is_none_or(|at| now - at >= 1.0) {
                    r.pose_traced_at.insert(n.reference, now);
                    info!("co-op trace: {:08X} host sends to player {} at {now:.3}: ({:.0}, {:.0}, {:.0}) in {:08X}", n.reference, id + 1, n.feet[0], n.feet[1], n.feet[2], n.space);
                }
            }
        }
        sent.retain(|_, s| now - s.at < 10.0 && s.left.is_none_or(|at| now - at < NPC_LINGER));
        if !poses.is_empty() {
            link.send_actors(id, &poses);
        }
    }
    r.dirty.clear();
    moved
}

/// How often a guest tells the host its perks when they have not changed (seconds): the
/// host may have missed it (a stream that started again, a guest that came back) [design].
const PERKS_EVERY: f32 = 15.0;

/// The item that tells the host the guest's perks, when they changed since `sent` or it
/// is time again (`sent`: what went last, and when); notes it as sent. Compares without
/// allocating when unchanged.
fn perks_due<I>(sent: &mut Option<(f32, Vec<u32>)>, perks: I, now: f32) -> Option<Vec<u8>>
where
    I: IntoIterator<Item = u32>,
    I::IntoIter: Clone,
{
    let iter = perks.into_iter();
    let due = match sent {
        None => true,
        Some((at, last)) => now - *at >= PERKS_EVERY || !last.iter().copied().eq(iter.clone()),
    };
    if !due {
        return None;
    }
    let list: Vec<u32> = iter.collect();
    let item = repl::pack_perks(&list);
    *sent = Some((now, list));
    Some(item)
}

/// How long an NPC counts as in a fight after its attack counter moves (seconds, as a
/// guest holds its aim after an attack: `coop::AIM_AFTER_ATTACK`) [design].
const FIGHT_HOLD: f32 = 1.5;

/// Whether the host's NPC `n` is in a fight at `now`: it aims, or its attack counter moved
/// within [`FIGHT_HOLD`] (noted in `seen`). A dead one is not.
fn fighting(seen: &HashMap<u32, (u8, f32)>, n: &NpcState, now: f32) -> bool {
    !n.has(npc_flag::DEAD) && (n.has(npc_flag::AIMING) || seen.get(&n.reference).is_some_and(|&(_, at)| now - at < FIGHT_HOLD))
}

/// Note which NPCs' attack counters moved at `now`.
fn note_attacks(seen: &mut HashMap<u32, (u8, f32)>, npcs: &[NpcState], now: f32) {
    for n in npcs {
        match seen.get_mut(&n.reference) {
            Some((count, at)) if *count != n.attacks => (*count, *at) = (n.attacks, now),
            Some(_) => {}
            // First seen: its count is the starting point, not an attack.
            None => {
                seen.insert(n.reference, (n.attacks, f32::NEG_INFINITY));
            }
        }
    }
    let here: BTreeSet<u32> = npcs.iter().map(|n| n.reference).collect();
    seen.retain(|r, _| here.contains(r));
}

/// A round's snapshot lag (ms) for the perf line: the (here - host) clock difference over
/// the lowest seen (`floor`), which it lowers. A host started again resets `floor`
/// (`Event::RelReset`).
fn snapshot_lag(floor: &mut Option<i64>, here_ms: u32, host_ms: u32) -> f32 {
    let off = i64::from(here_ms) - i64::from(host_ms);
    let low = floor.map_or(off, |f| f.min(off));
    *floor = Some(low);
    (off - low) as f32
}

#[allow(clippy::too_many_arguments)]
fn guest_side(commands: &mut Commands, coop: &mut Coop, sim: &mut nvf_play::sim::SimState, mut script: Option<&mut nvf_play::script::ScriptState>, mut residents: Option<&mut Residents>, (loc, player, phys): (Option<&Location>, Option<&Player>, Option<&nvf_play::phys::PhysState>), now: f32) -> Vec<u32> {
    // The references whose place changed here (their collision follows).
    let mut moved = Vec::new();
    let Some(link) = coop.link.as_ref() else { return moved };
    let r = &mut coop.repl;
    let shared_items = r.shared_items;
    // Drops and pickups a full stream refused go first, in order.
    r.loose_out.flush(|to, item| link.send_reliable(to, item));
    for e in std::mem::take(&mut r.inbox) {
        match e {
            // What its NPCs did, in its place among their poses.
            Event::Acts { acts, .. } => {
                for a in &acts {
                    if let nvf_coop::acts::Who::Npc(n) = a.who {
                        match coop.npcs.get_mut(&n) {
                            Some(t) => t.acts.told(a, now),
                            // One that came near: its first pose is behind this.
                            None => r.early_acts.push((*a, now)),
                        }
                    }
                }
            }
            Event::RelReset { .. } => {
                info!("replication: the host's stream starts again");
                r.hit_companions_in = None;
                r.early_acts.clear();
                // Its NPCs' attack counts may start again with it.
                for t in coop.npcs.values_mut() {
                    t.acts = acts::CopyActs::default();
                }
                // What it said of its hurt actors is said again.
                if let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) {
                    g.coop_vitals.clear();
                }
                r.perks_sent = None;
                r.loot.host_restarted();
                // A host started again counts its clock from zero: the lag is measured over
                // the new run's lowest (124204 ms read after a load's handoff, 2-6 ms
                // before, otherwise [observed: buckallobill, in game, FNV 1.4.0.525]). Only the perf line reads it.
                r.lag_floor = None;
                r.lag.clear();
            }
            Event::Reliable { item, .. } => {
                if let Some(changes) = repl::unpack_changes(&item) {
                    for c in changes {
                        if local_clone_ref(&sim.world, c.reference) && !takes_retired_number(&sim.world, &c) {
                            continue;
                        }
                        // What this game's physics carries is its own until it is put
                        // down (the host follows it, `send_carry`).
                        if r.carrying.is_some_and(|(id, _)| id == c.reference) && c.value.comp() == comp::PLACE {
                            continue;
                        }
                        r.applied += 1;
                        // The host's disable of an actor it was drawing: its NPC samples
                        // from before must not show it here again (`place_like_host`), and
                        // this game stops following it (disabled NPCs came back "enabled
                        // as in the host's world" for 5-9 s, one for good, otherwise
                        // [observed: buckallobill, in game, FNV 1.4.0.525]).
                        if let Value::Enabled { enabled, deleted } = c.value {
                            r.enabled_heard.insert(c.reference, now);
                            if enabled && !deleted {
                                coop.host_disabled.remove(&c.reference);
                            } else if coop.host_disabled.insert(c.reference) && coop.npcs.remove(&c.reference).is_some() {
                                info!("replication: the host disabled {:#010X}: not followed here any more", c.reference);
                            }
                        }
                        if let Value::Pose { bones } = &c.value {
                            r.poses_in.push((c.reference, bones.clone()));
                        }
                        // The host's destroyed door or activator stays unusable here too.
                        if let (Value::Destroyed(on), Some(g)) = (&c.value, script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game)) {
                            if g.follow_host_destroyed(FormId(c.reference), *on) {
                                r.corrections += 1;
                                *r.corrected.entry((c.reference, comp::DESTROYED)).or_default() += 1;
                                info!("replication: {:#010X} is {} in the host's world: here too", c.reference, if *on { "destroyed" } else { "not destroyed" });
                            }
                        }
                        // This player's own pickup of the item, in this very frame, before the
                        // host's word that it took it: both took it, and the host's player has
                        // it. The pickup is asked of the host like any other (and refused).
                        let took_here_first = took_here_first(sim, &c);
                        let followed = followed_place(&r.heard_place, sim, &c);
                        if matches!(c.value, Value::Place { .. }) {
                            r.heard_place.insert(c.reference, c.value.clone());
                        }
                        // A look dresses this game's copy of an actor, adding a worn item it
                        // lacks: not a put into a body the player has open (`loot::flush`).
                        let dressing = matches!(c.value, Value::Look { .. }) && r.loot.watching(c.reference);
                        if dressing {
                            super::loot::flush(link, &mut r.loot, sim, c.reference);
                        }
                        let applied = apply_heard(sim, r, &c, residents.as_deref_mut(), commands);
                        if dressing {
                            super::loot::resync(&mut r.loot, sim, c.reference);
                        }
                        if applied {
                            if !followed {
                                r.corrections += 1;
                                *r.corrected.entry((c.reference, c.value.comp())).or_default() += 1;
                            }
                            if matches!(c.value.comp(), comp::PLACE | comp::ITEM) && !moved.contains(&c.reference) {
                                moved.push(c.reference);
                            }
                        }
                        // The host's verdict on whether it is hostile to the players,
                        // this game's view of it (`Game::would_attack_player_in_view`).
                        if let (Value::Anim { hostile, .. }, Some(g)) = (&c.value, script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game)) {
                            let rf = FormId(c.reference);
                            g.coop_verdicts.insert(rf);
                            if *hostile {
                                g.coop_hostile.insert(rf);
                            } else {
                                g.coop_hostile.remove(&rf);
                            }
                        }
                        // The host's word on a hurt actor's Health, for this game's enemy
                        // health bar and the rest that reads it (`Game::coop_vitals`).
                        if let (Value::Health { cur, full, dt, dr, fighting }, Some(g)) = (&c.value, script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game)) {
                            set_vitals(g, FormId(c.reference), (*cur, *full, *dt, *dr, *fighting));
                        }
                        match c.value {
                            Value::Item { base, count, .. } if !is_clone_alias(FormId(base)) => {
                                r.host_items.insert(c.reference);
                                // Not one this player has already taken (a digest sends it again).
                                if !sim.world.peek(FormId(c.reference)).is_some_and(|s| s.deleted()) {
                                    r.shared.insert(c.reference, (base, count));
                                }
                            }
                            Value::Enabled { deleted: true, .. } if r.shared.contains_key(&c.reference) && !took_here_first => {
                                r.host_took.insert(c.reference);
                            }
                            _ => {}
                        }
                    }
                } else if let Some(c) = repl::unpack_carry(&item) {
                    // The host carries this object: this game's copy goes where the
                    // host has it (not one this game holds itself).
                    if r.carrying.is_some_and(|(id, _)| id == c.reference) || local_clone_ref(&sim.world, c.reference) {
                        continue;
                    }
                    let rf = FormId(c.reference);
                    let Ok(s) = sim.world.get(rf) else { continue };
                    s.pos = c.pos;
                    s.rot = c.rot;
                    r.carries_heard += 1;
                    if !moved.contains(&c.reference) {
                        moved.push(c.reference);
                    }
                    if c.done {
                        info!("replication: the host put {} {rf} down at {:?}", sim.ref_name(None, rf.0).as_deref().unwrap_or("?"), c.pos);
                    }
                } else if let Some(l) = repl::unpack_loose(&item) {
                    guest_loose(link, r, sim, l, &mut moved);
                } else if let Some(l) = nvf_coop::loot::unpack_loot(&item) {
                    r.loot_in.push((0, l));
                } else if let Some(b) = repl::unpack_blast(&item) {
                    r.blasts_in.push(b);
                } else if let Some(i) = repl::unpack_impact(&item) {
                    r.impacts_in.push(i);
                } else if let Some(t) = repl::unpack_trap(&item) {
                    // A thrown mine the host gave back, or a mine's fuse.
                    r.traps_in.push((0, t, None));
                } else if let Some(shot) = repl::unpack_shot(&item) {
                    if r.shots_in.len() < SHOTS_IN_MAX {
                        r.shots_in.push(shot);
                    }
                } else if let Some(effects) = repl::unpack_effects(&item) {
                    // Played as this game's own scripts' would be (the sound at the
                    // reference, which this game has too).
                    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                        for e in effects {
                            let g = &mut rt.game;
                            r.effects_played += 1;
                            match e {
                                Effect::Sound { sound, at_ref, .. } => g.sound_requests.push(fnv_game::sound::SoundRequest { sound: FormId(sound), at: Some(FormId(at_ref)), system: false, id: 0, point: None }),
                                Effect::Music { music } => g.music_requests.push(FormId(music)),
                                Effect::Summon { interior, world, pos, yaw } => {
                                    info!("replication: the host's script moved it: this player goes too");
                                    r.summon = Some((interior, world, pos, yaw));
                                }
                                Effect::Anim { on, group, flag, settled } => {
                                    let name = g.anim_group_name(group);
                                    if settled {
                                        if let Some(name) = name {
                                            g.anims.show_asked(FormId(on), group, name);
                                        }
                                    } else {
                                        g.ask_anim(fnv_game::anims::AnimRequest { on: FormId(on), group, name, start: fnv_game::anims::Start::from_flag(i32::from(flag)) });
                                    }
                                }
                                Effect::AnimReset { on } => g.anims.reset(FormId(on)),
                                // A checkpoint's hand-over is the progress side's (piece 3):
                                // the host sends none.
                                Effect::Checkpoint { .. } => {}
                                Effect::Dismember { .. } => r.dismembered.push(e),
                                Effect::Sync { serial, done } => {
                                    if done {
                                        info!("replication: the host's answer {serial}: this game holds the host's world here");
                                        r.sync_done = Some(serial);
                                    }
                                }
                                Effect::Games { extra } => {
                                    if coop.host_extra != Some(extra) {
                                        info!("replication: the host's extra games: {}", if extra { "on" } else { "off" });
                                    }
                                    coop.host_extra = Some(extra);
                                }
                                Effect::Standing { shared, reps } => {
                                    let heard: Option<std::collections::BTreeMap<FormId, [f64; 2]>> = shared.then(|| reps.iter().map(|&(rep, [infamy, fame])| (FormId(rep), [f64::from(infamy), f64::from(fame)])).collect());
                                    if g.coop_standing.host_reputation.is_some() != heard.is_some() {
                                        info!("replication: the host's faction standing: {}", if shared { "shared" } else { "this player's own" });
                                    }
                                    g.coop_standing.host_reputation = heard;
                                }
                                Effect::Lobby { rows } => {
                                    if coop.host_lobby.as_ref() != Some(&rows) {
                                        info!("replication: the host's lobby settings: {} row(s)", rows.len());
                                    }
                                    coop.host_lobby = Some(rows);
                                }
                                Effect::Shown { message } => {
                                    g.coop_notice_message(FormId(message));
                                }
                                Effect::Heard { sound, system } => g.sound_requests.push(fnv_game::sound::SoundRequest { sound: FormId(sound), at: None, system, id: 0, point: None }),
                                Effect::Rules { friendly_fire } => {
                                    if coop.friendly_fire != friendly_fire {
                                        info!("replication: the host's rules: friendly fire {}", if friendly_fire { "on" } else { "off" });
                                    }
                                    coop.friendly_fire = friendly_fire;
                                    if friendly_fire {
                                        r.hit_companions_in = None;
                                        g.coop_hit_companions.clear();
                                    }
                                }
                                Effect::HitCompanion { actor, last } => {
                                    if let Some(roster) = receive_hit_companion(&mut r.hit_companions_in, actor, last) {
                                        g.coop_hit_companions = roster;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Event::Actors { ms, here_ms, poses } => {
                r.lag.push(snapshot_lag(&mut r.lag_floor, here_ms, ms));
                r.poses_heard += poses.len() as u64;
                for p in poses {
                    if coop.host_disabled.contains(&p.reference) || local_clone_ref(&sim.world, p.reference) {
                        continue;
                    }
                    let Some(s) = r.slow.get(&p.reference).filter(|s| s.space != 0) else { continue };
                    let flags = p.flags | if s.dead { npc_flag::DEAD } else { 0 };
                    let n = NpcState {
                        reference: p.reference,
                        feet: p.feet,
                        heading: p.heading,
                        pitch: p.pitch,
                        flags,
                        weapon: s.weapon,
                        attacks: p.attacks,
                        blocks: p.blocks,
                        furniture: s.furniture,
                        base: s.base,
                        level: s.level,
                        all_levels: s.all_levels,
                        rolls: s.rolls,
                        hostile: s.hostile,
                        space: s.space,
                    };
                    if super::traced(p.reference) {
                        info!("co-op trace: {:08X} pose heard at {now:.3}: ({:.0}, {:.0}, {:.0})", p.reference, n.feet[0], n.feet[1], n.feet[2]);
                    }
                    let t = coop.npcs.entry(p.reference).or_default();
                    for (a, at) in r.early_acts.extract_if(.., |(a, _)| a.who == nvf_coop::acts::Who::Npc(p.reference)) {
                        t.acts.told(&a, at);
                    }
                    if t.samples.back().is_some_and(|(at, was)| {
                        was.space != n.space
                            || (now - *at > NPC_GAP && Vec3::from_array(was.feet).distance(Vec3::from_array(n.feet)) > NPC_JUMP)
                    }) {
                        t.samples.clear();
                        t.delay = 0.0;
                    }
                    t.heard(now, n);
                }
            }
            _ => {}
        }
    }
    r.early_acts.retain(|(_, at)| now - at < acts::WAIT);
    guest_drops(link, r, sim, phys, now);
    // The perks and traits of this game's character, for the host's scripts that run for
    // it (a perk trigger it walks into that asks `player.HasPerk`).
    if let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) {
        if let Some(item) = perks_due(&mut r.perks_sent, rt.game.player.perks.keys().map(|p| p.0), now) {
            let _ = link.send_reliable(None, item);
        }
    }
    // The digest of what this game holds near its player.
    if now - r.last_digest >= DIGEST_EVERY {
        r.last_digest = now;
        let (Some(loc), Some(player)) = (loc, player) else { return moved };
        let place = place_of(loc);
        let feet = player.feet;
        // Not this game's own created references, nor its actors hidden as not in the
        // host's world here (`not_in_hosts_world`).
        let hidden = &coop.hidden;
        let refs: Vec<FormId> = sim.world.changed().map(|(k, _)| k).filter(|&k| k != FormId::PLAYER_REF && k.0 < GUEST_CREATED && !hidden.contains(&k)).collect();
        let mut d = Digest { refs: Vec::new() };
        // With the enable parents of what is here, wherever they stand: a parent this
        // game alone enabled (its own player's Wild Wasteland enabler) is the host's again
        // (issue #7743).
        let children = super::enable_children(sim.world.placed);
        for rf in refs {
            if in_area_or_enabling(&sim.world, &children, rf, place, feet) {
                if let Some(v) = world_values(&sim.world, rf, shared_items) {
                    d.refs.push((rf.0, digest_of_ref(rf, &v)));
                }
            }
        }
        for item in repl::pack_digest(&d, ITEM) {
            // A full stream refuses it; the stream starts again and resends the whole state.
            let _ = link.send_reliable(None, item);
        }
    }
    moved
}

/// The place reference `rf` has here, as the stream carries it.
fn place_here(sim: &nvf_play::sim::SimState, rf: u32) -> Option<Value> {
    let st = sim.world.peek(FormId(rf))?;
    Some(Value::Place { cell: st.cell.map_or(0, |c| c.0), pos: st.pos, rot: st.rot, scale: st.scale.unwrap_or(0.0) })
}

/// Whether the host's change `c` only moves on a place this game still has as the host
/// last sent it ([`Repl::heard_place`]): the host's object moving, not this game's copy
/// put right.
fn followed_place(heard: &HashMap<u32, Value>, sim: &nvf_play::sim::SimState, c: &Change) -> bool {
    matches!(c.value, Value::Place { .. }) && heard.get(&c.reference).is_some_and(|h| place_here(sim, c.reference).as_ref() == Some(h))
}

/// A guest: apply one of the host's changes here ([`apply`]); whether it changed anything.
/// A loose item this player took and the host has not answered for stays taken: the host's
/// word that it still lies there is older than the pickup (a digest's resend), and putting
/// it back let the player take it a second time. What is not an actor and came, went or
/// was made here follows in its collision and drawing ([`Repl::refreshed`]): a player's drop
/// made here by `Value::Item` had neither, and hung where it was made until the cell loaded
/// again.
fn apply_heard(sim: &mut nvf_play::sim::SimState, r: &mut Repl, c: &Change, residents: Option<&mut Residents>, commands: &mut Commands) -> bool {
    if r.held.contains_key(&c.reference) && matches!(c.value, Value::Enabled { deleted: false, .. }) {
        return false;
    }
    if !apply(sim, &mut r.slow, c, residents, commands, r.shared_items) {
        return false;
    }
    if matches!(c.value, Value::Enabled { .. } | Value::Exists { .. } | Value::Item { .. }) && !sim.is_actor(c.reference) {
        r.refreshed.push(c.reference);
    }
    true
}

/// Whether `reference` is a live temporary clone of this game's own: another game's
/// reference of the same number is not it (#9436). A retired clone's number is free
/// (`World::place_as`).
fn local_clone_ref(world: &fnv_sim::World, reference: u32) -> bool {
    world.peek(FormId(reference)).is_some_and(|state| is_clone_alias(state.base))
}

/// Whether the host's change `c` makes an ordinary reference under the number of a
/// temporary clone this game has deleted since it was started or loaded: the clone is gone
/// but its state is still here, and nothing else of the host's may touch it (#9436).
fn takes_retired_number(world: &fnv_sim::World, c: &Change) -> bool {
    matches!(c.value, Value::Exists { base, .. } if !is_clone_alias(FormId(base))) && world.peek(FormId(c.reference)).is_some_and(|s| s.deleted())
}

/// Apply one of the host's changes here; whether it changed anything.
fn apply(sim: &mut nvf_play::sim::SimState, slow: &mut HashMap<u32, Slow>, c: &Change, residents: Option<&mut Residents>, commands: &mut Commands, shared_items: bool) -> bool {
    let rf = FormId(c.reference);
    let w = &mut sim.world;
    if local_clone_ref(w, c.reference) && !(takes_retired_number(w, c) && w.retire_deleted(rf)) {
        return false;
    }
    match &c.value {
        Value::Enabled { enabled, deleted } => {
            let item = w.peek(rf).map(|s| s.base).or_else(|| w.placed.get(rf).map(|p| p.base)).and_then(|b| w.forms.item(b)).is_some();
            let shared = w.peek(rf).is_some_and(|s| s.player_drop);
            let Ok(st) = w.get(rf) else { return false };
            let was = (st.enabled(), st.deleted());
            let _ = w.set_enabled(rf, *enabled);
            // A loose item this player took stays taken here (per-player loot); a player's
            // dropped item is the host's world's, and so is every item while shared loot is on
            // (bidirectional host authority restores a refused guest pickup's world copy and
            // keeps digests convergent; mid-session toggle duplication is documented in
            // docs/design/coop-social.md).
            if !item || shared || shared_items {
                let _ = w.set_deleted(rf, *deleted);
            }
            w.peek(rf).is_some_and(|s| (s.enabled(), s.deleted()) != was)
        }
        Value::Place { cell, pos, rot, scale } => {
            let Ok(st) = w.get(rf) else { return false };
            let new_cell = (*cell != 0).then_some(FormId(*cell));
            let new_scale = (*scale != 0.0).then_some(*scale);
            let changed = st.cell != new_cell || st.pos != *pos || st.rot != *rot || st.scale != new_scale;
            st.cell = new_cell;
            st.pos = *pos;
            st.rot = *rot;
            st.scale = new_scale;
            changed
        }
        Value::Open(o) => {
            let Ok(st) = w.get(rf) else { return false };
            let changed = st.open != *o;
            st.open = *o;
            changed
        }
        Value::Lock { has, locked, level } => {
            let was = w.lock_of(rf).map(|l| (l.locked, l.level));
            let _ = match (has, locked) {
                (true, true) => w.lock(rf, Some(*level)),
                _ => w.unlock(rf),
            };
            w.lock_of(rf).map(|l| (l.locked, l.level)) != was
        }
        Value::Exists { base, cell, pos, rot } => {
            if w.peek(rf).is_some() || is_clone_alias(FormId(*base)) {
                return false;
            }
            match w.place_as(rf, FormId(*base), (*cell != 0).then_some(FormId(*cell)), *pos, *rot) {
                Ok(_) => {
                    info!("replication: the host's {} {rf} made here", w.forms.get(FormId(*base)).and_then(|b| b.edid.clone()).unwrap_or_default());
                    true
                }
                Err(e) => {
                    warn!("replication: the host's {rf} cannot be made here: {e:?}");
                    false
                }
            }
        }
        Value::Item { base, count, cell, pos, rot, data } => {
            if is_clone_alias(FormId(*base)) {
                return false;
            }
            // What it carries is the dropped unit's, so a pickup here gets the item as it
            // was dropped (its condition and mods), not a new one.
            let extra = extra_of(data);
            if let Some((had, had_extra)) = w.peek(rf).map(|s| (s.count, s.extra)) {
                let Ok(st) = w.get(rf) else { return false };
                st.count = *count;
                st.extra = extra;
                st.player_drop = true;
                return had != *count || had_extra != extra;
            }
            match w.place_as(rf, FormId(*base), (*cell != 0).then_some(FormId(*cell)), *pos, *rot) {
                Ok(_) => {
                    if let Ok(st) = w.get(rf) {
                        st.count = *count;
                        st.extra = extra;
                        st.player_drop = true;
                    }
                    info!("replication: a player's dropped {} x{count} {rf} lies here too", w.forms.get(FormId(*base)).and_then(|b| b.edid.clone()).unwrap_or_default());
                    true
                }
                Err(e) => {
                    warn!("replication: a player's dropped {rf} cannot be made here: {e:?}");
                    false
                }
            }
        }
        Value::Life { dead } => {
            let s = slow.entry(c.reference).or_default();
            let changed = s.dead != *dead;
            s.dead = *dead;
            changed
        }
        Value::Anim { furniture, weapon, hostile, space } => {
            let s = slow.entry(c.reference).or_default();
            let changed = (s.furniture, s.weapon, s.space) != (*furniture, *weapon, *space);
            (s.furniture, s.weapon, s.space) = (*furniture, *weapon, *space);
            // The compass's hostile mark (`Game::coop_hostile`, set by `guest_side`).
            s.hostile = *hostile;
            changed
        }
        // Laid down by [`corpses_in`].
        Value::Pose { .. } => false,
        // Taken into the game's own state by [`guest_side`].
        Value::Destroyed(_) => false,
        // Kept by `guest_side` in `Game::coop_vitals`, not in the world.
        Value::Health { .. } => false,
        Value::Look { base, level, all_levels, rolls, worn } => {
            if is_clone_alias(FormId(*base)) {
                return false;
            }
            let s = slow.entry(c.reference).or_default();
            (s.base, s.level, s.all_levels, s.rolls) = (*base, *level, *all_levels, *rolls);
            // The body's inventory is this player's own loot, not the host's.
            if s.dead {
                return false;
            }
            let items: Vec<FormId> = worn.iter().map(|&i| FormId(i)).filter(|&i| !is_clone_alias(i)).collect();
            let dressed = w.wear_as(rf, &items).unwrap_or(false);
            if dressed {
                info!("replication: {rf} dressed as in the host's game ({} items)", items.len());
                if let Some(res) = residents {
                    res.redraw(commands, c.reference);
                }
            }
            dressed
        }
    }
}

/// How long a guest's dropped item lies still (within [`DROP_STILL`] units) before it goes
/// to the host as at rest: its body need not sleep (a dropped pistol lay still for 10 s
/// without sleeping [observed: buckallobill, in game, FNV 1.4.0.525]).
const DROP_REST: f32 = 0.5;
const DROP_STILL: f32 = 1.0;

/// The host: a guest's dropped item or pickup (module notes), checked first
/// (`checks::dropped`, `checks::took`): `guest` is where the guest's newest state put it.
#[allow(clippy::type_complexity)]
fn host_loose(link: &Link, r: &mut Repl, (host_checks, guest, phys): (&mut checks::HostChecks, Option<&checks::Guest>, Option<&nvf_play::phys::PhysState>), sim: &mut nvf_play::sim::SimState, id: u8, l: Loose, now: f32) {
    match l {
        Loose::Dropped { local, base, count, cell, pos, rot, data } => {
            // In the guest's space: the cell indoors, its worldspace outdoors. A refused
            // drop gets no answer: the guest's copy stays its own (`Loose::Refused` would
            // take items from it).
            let space = sim.world.placed.world_of(FormId(cell)).map_or(cell, |w| w.0);
            if let Err(why) = checks::dropped(guest.map(|g| g.space), space) {
                super::refused_by(host_checks, id, why, now);
                return;
            }
            let cell_of = (cell != 0).then_some(FormId(cell));
            match host_make_drop(sim, base, cell_of, pos, rot, count, &data) {
                Ok(made) => {
                    r.loose += 1;
                    info!("replication: player {} dropped {} x{count}{} at {pos:?} in cell {:#010X}: made here as {made}, every player sees it", id + 1, sim.name(FormId(base)).as_deref().unwrap_or("?"), if data.is_plain() { String::new() } else { format!(" ({data:?})") }, cell_of.map_or(0, |c| c.0));
                    // Its collision and drawing at once, as a drop of this game's own.
                    r.refreshed.push(made.0);
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Made { local, host: made.0 });
                    // A guest's drops lying here are bounded: its oldest goes.
                    if let Some(old) = host_checks.dropped(id, made.0) {
                        let _ = sim.world.set_deleted(FormId(old), true);
                        r.refreshed.push(old);
                        info!("replication: player {}'s oldest drop {old:#010X} taken away: at most {} of its drops lie in the world", id + 1, checks::DROPS_KEPT);
                    }
                }
                Err(e) => warn!("replication: player {}'s dropped {base:#010X} cannot be made here: {e:?}", id + 1),
            }
        }
        Loose::Took { reference } => {
            r.loose += 1;
            // Lying, but not where this guest can take it: given back as a late one is.
            let reach = match guest {
                Some(g) => checks::took(&checks::SimWorld { sim, combat: None, phys }, g, reference, r.shared_items),
                None => Err(checks::why::TAKE_TARGET),
            };
            let name = sim.ref_name(None, reference).as_deref().unwrap_or("?").to_string();
            match decide_take(sim, host_checks, r.shared_items, reference, reach) {
                Take::Grant { count } => {
                    info!("replication: player {} took {name} x{count} {reference:#010X}: gone for every player", id + 1);
                    // Gone here: its collision and drawing go with it.
                    r.refreshed.push(reference);
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Granted { reference });
                }
                Take::Refuse { base, count, data, why } => {
                    match why {
                        Some(why) => super::refused_by(host_checks, id, why, now),
                        None => info!("replication: player {} took {name} {reference:#010X}, but it was already taken: it does not get it", id + 1),
                    }
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Refused { reference, base, count, data });
                }
                Take::Unknown => {
                    warn!("replication: player {} took {reference:#010X}, which is no player's dropped item here{}: refused", id + 1, if r.shared_items { " nor an item of the world" } else { "" });
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Refused { reference, base: 0, count: 0, data: ItemData::default() });
                }
            }
        }
        Loose::Made { .. } | Loose::Refused { .. } | Loose::Granted { .. } => {}
    }
}

/// Commit a complete roster, even when it spans multiple reliable items.
fn receive_hit_companion(roster: &mut Option<BTreeSet<FormId>>, actor: u32, last: bool) -> Option<BTreeSet<FormId>> {
    if actor == 0 {
        *roster = Some(BTreeSet::new());
    } else {
        roster.as_mut()?.insert(FormId(actor));
    }
    if last { roster.take() } else { None }
}

/// How many refused loose messages wait at most; past it the oldest goes, with a warning.
const LOOSE_WAITING_MAX: usize = 1024;

/// The players' drop, pickup and answer messages (`Loose`) are events, not state: a full
/// reliable stream refuses one, and the stream starting again does not send it again (it
/// sends the world's state). A lost pickup left the host's copy lying, and the next pickup
/// took it again. A refused one waits here and goes again, once, before any later one to
/// the same player, so each player gets them in the order they were made.
#[derive(Default)]
struct LooseOut {
    waiting: std::collections::VecDeque<(Option<u8>, Vec<u8>)>,
}

impl LooseOut {
    /// Send `item` to `to` through `push` (the reliable stream's: false when full), or keep
    /// it to go after those to `to` that still wait.
    fn send(&mut self, to: Option<u8>, item: Vec<u8>, mut push: impl FnMut(Option<u8>, Vec<u8>) -> bool) {
        if self.waiting.iter().any(|(t, _)| *t == to) || !push(to, item.clone()) {
            if self.waiting.len() >= LOOSE_WAITING_MAX {
                if let Some((t, _)) = self.waiting.pop_front() {
                    warn!("replication: {LOOSE_WAITING_MAX} drop and pickup messages wait for a full stream: the oldest (to {t:?}) is dropped");
                }
            }
            self.waiting.push_back((to, item));
        }
    }

    /// Those waiting go again, in order; for each player, up to the first the stream still
    /// refuses.
    fn flush(&mut self, mut push: impl FnMut(Option<u8>, Vec<u8>) -> bool) {
        let mut full: Vec<Option<u8>> = Vec::new();
        self.waiting.retain(|(to, item)| {
            if full.contains(to) {
                return true;
            }
            if push(*to, item.clone()) {
                return false;
            }
            full.push(*to);
            true
        });
    }
}

/// Send a loose message on the reliable stream, or keep it to go again ([`LooseOut`]).
fn send_loose(link: &Link, out: &mut LooseOut, to: Option<u8>, l: &Loose) {
    out.send(to, repl::pack_loose(l), |to, item| link.send_reliable(to, item));
}

/// The host makes what a guest dropped: `count` of `base` lying at `pos`, a player's drop,
/// as the guest's inventory entry was (its condition, mods, magazine and owner, held to
/// bounds again here even though the rules checked them).
fn host_make_drop(sim: &mut nvf_play::sim::SimState, base: u32, cell: Option<FormId>, pos: [f32; 3], rot: [f32; 3], count: i32, data: &ItemData) -> Result<FormId, fnv_sim::world::SimError> {
    if is_clone_alias(FormId(base)) {
        return Err(fnv_sim::world::SimError::UnsupportedTemporaryBase(FormId(base)));
    }
    let made = sim.world.place(FormId(base), cell, pos, rot, count)?;
    if let Ok(s) = sim.world.get(made) {
        s.player_drop = true;
        s.extra = extra_of(data);
    }
    Ok(made)
}

/// What the host's world says of a guest's pickup.
#[derive(Debug, Clone, PartialEq)]
enum Take {
    /// First and in reach: the item is the guest's and gone for every player.
    Grant { count: i32 },
    /// Not the guest's (taken first, out of reach): the units it asked for, with `why` the
    /// reach check's reason (none: another player was first).
    Refuse { base: u32, count: i32, data: ItemData, why: Option<&'static str> },
    /// No player's dropped item is that reference here (nor an item of the world when shared loot is on).
    Unknown,
}

/// The host's world decides a guest's pickup of `reference`, once: a player's dropped
/// item, and with shared loot on (`shared_items`) any item of the world, is deleted by
/// the first to take it, so a second player's pickup of the same item (the host's own
/// included) finds it gone and is refused. `reach` is [`checks::took`]'s verdict.
fn decide_take(sim: &mut nvf_play::sim::SimState, host_checks: &mut checks::HostChecks, shared_items: bool, reference: u32, reach: checks::Verdict) -> Take {
    let rf = FormId(reference);
    // An item the plugins place counts like a player's drop when shared loot is on, whoever
    // took it first having taken it for everyone. One nobody has touched has no state yet.
    if shared_items && sim.world.peek(rf).is_none() && sim.world.placed.get(rf).is_some_and(|p| sim.forms.item(p.base).is_some()) {
        let _ = sim.world.get(rf);
    }
    let Some((base, count, lying, data)) = sim
        .world
        .peek(rf)
        .filter(|s| !is_clone_alias(s.base) && (s.player_drop || (shared_items && sim.forms.item(s.base).is_some())))
        .map(|s| (s.base.0, s.count, !s.deleted() && s.enabled(), data_of(&s.extra)))
    else {
        return Take::Unknown;
    };
    match (lying, reach) {
        (true, Ok(())) => {
            let _ = sim.world.set_deleted(rf, true);
            host_checks.taken(reference);
            Take::Grant { count }
        }
        (true, Err(why)) => Take::Refuse { base, count, data, why: Some(why) },
        (false, _) => Take::Refuse { base, count, data, why: None },
    }
}

/// What a guest's pickup put in its inventory, taken out until the host answers.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Held {
    base: FormId,
    extra: fnv_sim::inventory::Extra,
    count: i32,
    /// Real seconds it was taken out.
    at: f32,
}

/// How long a pickup waits for the host's answer before its units go back [design: the
/// host answers every request on the reliable stream, so this is a host that is gone].
const HELD_SECONDS: f32 = 30.0;

/// A guest's pickup of `count` of `base` as `extra` (the dropped item's own state, which
/// the game's pickup put in the inventory as it was): exactly those units come out of the
/// inventory again, not others of the same row (a unit at the same condition with another
/// owner or magazine, or the worn one stays). What came out is returned; if the inventory
/// no longer has them (used, dropped again) less or nothing is.
pub(super) fn hold_pickup(sim: &mut nvf_play::sim::SimState, base: FormId, extra: &fnv_sim::inventory::Extra, count: i32, now: f32) -> Option<Held> {
    if count <= 0 {
        return None;
    }
    let want = fnv_sim::inventory::Extra { equipped: false, ..*extra };
    let units = fnv_sim::inventory::Pick::row(Some(want.condition_or_whole()), want.mods);
    let inv = sim.world.inventory_mut(FormId::PLAYER_REF).ok()?;
    // Take only unequipped groups in the row (`Inventory::take_at` takes unequipped
    // before equipped), so an equipped unit of the same row is never removed, re-added,
    // or re-synced.
    let unequipped = inv
        .groups()
        .filter(|&(k, e, _)| k == base && !e.equipped && e.picked(units))
        .fold(0i32, |acc, (_, _, n)| acc.saturating_add(n));
    if unequipped <= 0 {
        return None;
    }
    let mut need = count;
    let mut got = 0;
    for (e, n) in inv.take_at(base, unequipped, units) {
        let mine = if e == want { n.min(need) } else { 0 };
        need -= mine;
        got += mine;
        if n > mine {
            inv.add_extra(base, n - mine, e);
        }
    }
    (got > 0).then_some(Held { base, extra: want, count: got, at: now })
}

/// The host answered a held pickup: a grant puts the units in the inventory, anything else
/// drops them (the other player has the item). Returns how many went in.
fn settle_pickup(sim: &mut nvf_play::sim::SimState, held: Held, granted: bool) -> i32 {
    if !granted {
        return 0;
    }
    sim.world.add_item_extra(FormId::PLAYER_REF, held.base, held.count, held.extra).map_or(0, |_| held.count)
}

/// The host's word that it took the item `c` names, heard after this player's own pickup of
/// it: the item is already deleted here, so both took it.
fn took_here_first(sim: &nvf_play::sim::SimState, c: &repl::Change) -> bool {
    matches!(c.value, Value::Enabled { deleted: true, .. }) && sim.world.peek(FormId(c.reference)).is_some_and(|s| s.deleted())
}

/// Every pickup still held out of the inventory goes back in (the host cannot answer it).
fn return_held(sim: &mut nvf_play::sim::SimState, r: &mut Repl) -> i32 {
    r.held.drain().map(|(_, held)| settle_pickup(sim, held, true)).sum()
}

/// A guest: the host's answer about its drop or pickup.
fn guest_loose(link: &Link, r: &mut Repl, sim: &mut nvf_play::sim::SimState, l: Loose, moved: &mut Vec<u32>) {
    match l {
        Loose::Made { local, host } => {
            r.loose += 1;
            if !guest_made(r, sim, FormId(local), FormId(host), moved) {
                // Taken back here before the host had it: taken there too.
                info!("replication: this player's dropped {local:#010X} was taken back before the host made it ({host:#010X}): taken there too");
                send_loose(link, &mut r.loose_out, None, &Loose::Took { reference: host });
            }
        }
        Loose::Granted { reference } => {
            r.loose += 1;
            match r.held.remove(&reference) {
                Some(held) => {
                    let n = settle_pickup(sim, held, true);
                    info!("replication: the host gave this player {reference:#010X}: {n} in the inventory now");
                }
                // A pickup this game did not hold (its own drop taken back before the host
                // made it): its inventory has the item already.
                None => info!("replication: the host confirmed {reference:#010X}"),
            }
        }
        Loose::Refused { reference, base, count, data } => {
            r.loose += 1;
            guest_refused(r, sim, reference, base, count, &data);
        }
        Loose::Dropped { .. } | Loose::Took { .. } => {}
    }
}

/// A guest: the host made this player's drop `lf` as `hf` (`Loose::Made`). This game's copy
/// takes the host's number: the same item for everyone. The copy it retires and the one it
/// makes get their collision and drawing at once ([`Repl::refreshed`]); before, the new one
/// had neither and hung where the drop was made, mid-fall, until the cell loaded again,
/// while the retired one kept its old collision. False when this game's copy is gone
/// already (taken back before the host made it).
fn guest_made(r: &mut Repl, sim: &mut nvf_play::sim::SimState, lf: FormId, hf: FormId, moved: &mut Vec<u32>) -> bool {
    let Some(s) = sim.world.peek(lf).filter(|s| !s.deleted() && s.enabled() && !is_clone_alias(s.base)).cloned() else { return false };
    let _ = sim.world.set_deleted(lf, true);
    if sim.world.peek(hf).is_none() && sim.world.place_as(hf, s.base, s.cell, s.pos, s.rot).is_ok() {
        if let Ok(n) = sim.world.get(hf) {
            n.count = s.count;
            n.extra = s.extra;
            n.player_drop = true;
        }
    }
    r.shared.insert(hf.0, (s.base.0, s.count));
    r.host_items.insert(hf.0);
    r.refreshed.extend([lf.0, hf.0]);
    if !moved.contains(&hf.0) {
        moved.push(hf.0);
    }
    info!("replication: this player's dropped {} {lf} is {hf} in the host's world", sim.name(s.base).as_deref().unwrap_or("?"));
    true
}

/// Apply the host's `Loose::Refused` answer on the guest: discard held units if the pickup
/// is still held, otherwise remove the refused units from the inventory (`give_back`).
fn guest_refused(r: &mut Repl, sim: &mut nvf_play::sim::SimState, reference: u32, base: u32, count: i32, data: &ItemData) {
    // An older host can name its own clone in the refusal. The guest's
    // matching alias is local and cannot identify the units to take away.
    if is_clone_alias(FormId(base)) {
        return;
    }
    if let Some(held) = r.held.remove(&reference) {
        // Held out of the inventory: nothing to give back, and nothing doubled.
        let _ = settle_pickup(sim, held, false);
        info!("replication: another player took {reference:#010X} first: this player does not get it");
    } else {
        // Not held (its units went back after the 30 s, or its own drop taken back
        // before the host made it): exactly the units the refusal names come out,
        // none if there are none.
        let back = give_back(sim, FormId(base), count, data);
        info!("replication: another player took {} {reference:#010X} first: {back} of {count} given back", sim.name(FormId(base)).as_deref().unwrap_or("?"));
    }
}

/// Give back what this game's pickup put in the inventory of an item another player took
/// first: `count` of `base` with exactly `data`'s condition, mods, magazine and owner, not
/// whichever of the same item come first (a damaged weapon's refusal must not take a sound one).
/// Returns how many went.
fn give_back(sim: &mut nvf_play::sim::SimState, base: FormId, count: i32, data: &ItemData) -> i32 {
    // Exactly the units named (condition, mods, magazine and owner), as a held pickup comes out.
    hold_pickup(sim, base, &extra_of(data), count, 0.0).map_or(0, |h| h.count)
}

/// A guest: its own drops that came to rest go to the host, and its pickups of the
/// players' dropped items are asked of it (module notes).
/// A guest's own drop not yet sent: (its reference, base, count, cell, pos, rot, its condition,
/// mods, magazine and owner).
type OwnDrop = (FormId, u32, i32, u32, [f32; 3], [f32; 3], ItemData);

/// A guest's own dropped items lying here not yet sent to the host: created by this game
/// ([`GUEST_CREATED`] and up), and none the host's world sent (`host_items`). A host's
/// world can number its own created references in that range too (its counter is its
/// save's), and before, each of its dropped items that came to a guest went back to the
/// host as the guest's drop, made there again, and so on: a few drops became 40 after a
/// rejoin (#6098).
fn own_drops(world: &fnv_sim::World, drops_sent: &BTreeSet<u32>, host_items: &BTreeSet<u32>) -> Vec<OwnDrop> {
    world
        .created()
        .filter(|(k, s)| k.0 >= GUEST_CREATED && s.player_drop && !is_clone_alias(s.base) && !s.deleted() && s.enabled() && !drops_sent.contains(&k.0) && !host_items.contains(&k.0))
        .map(|(k, s)| (k, s.base.0, s.count, s.cell.map_or(0, |c| c.0), s.pos, s.rot, data_of(&s.extra)))
        .collect()
}

fn guest_drops(link: &Link, r: &mut Repl, sim: &mut nvf_play::sim::SimState, phys: Option<&nvf_play::phys::PhysState>, now: f32) {
    let mine = own_drops(&sim.world, &r.drops_sent, &r.host_items);
    r.drops_waiting.retain(|k, _| mine.iter().any(|m| m.0 .0 == *k));
    for (k, base, count, cell, pos, rot, data) in mine {
        let (pos, rot, sleeping) = phys.and_then(|p| p.ref_pose_now(k.0)).unwrap_or((pos, rot, false));
        let w = r.drops_waiting.entry(k.0).or_insert((now, pos, now));
        if (w.1[0] - pos[0]).hypot(w.1[1] - pos[1]).hypot(w.1[2] - pos[2]) > DROP_STILL {
            (w.1, w.2) = (pos, now);
        }
        let (since, still) = (w.0, w.2);
        if !sleeping && now - still < DROP_REST && now - since < CARRY_FALL_MAX {
            continue;
        }
        send_loose(link, &mut r.loose_out, None, &Loose::Dropped { local: k.0, base, count, cell, pos, rot, data });
        r.drops_sent.insert(k.0);
        r.drops_waiting.remove(&k.0);
        r.loose += 1;
        info!("replication: this player dropped {} x{count} {k}, at rest at {pos:?}: it goes to the host", sim.name(FormId(base)).as_deref().unwrap_or("?"));
    }
    // A host that never answered (it is gone): the units go back.
    let stale: Vec<u32> = r.held.iter().filter(|(_, h)| now - h.at > HELD_SECONDS).map(|(k, _)| *k).collect();
    for k in stale {
        if let Some(held) = r.held.remove(&k) {
            warn!("replication: the host did not answer this player's pickup of {k:#010X} in {HELD_SECONDS} s: the item goes back in the inventory");
            let _ = settle_pickup(sim, held, true);
        }
    }
    let gone: Vec<u32> = r.shared.keys().copied().filter(|&k| sim.world.peek(FormId(k)).is_none_or(|s| s.deleted() || !s.enabled())).collect();
    for k in gone {
        r.shared.remove(&k);
        if r.host_took.remove(&k) {
            continue;
        }
        r.loose += 1;
        // The game's pickup put it in the inventory: out again until the host says it is
        // this player's (module notes).
        if let Some(held) = sim.world.peek(FormId(k)).map(|s| (s.base, s.extra, s.count)).and_then(|(b, e, n)| hold_pickup(sim, b, &e, n, now)) {
            r.held.insert(k, held);
        }
        info!("replication: this player took the dropped {} {k:#010X}: asked of the host", sim.ref_name(None, k).as_deref().unwrap_or("?"));
        send_loose(link, &mut r.loose_out, None, &Loose::Took { reference: k });
    }
}

fn perf_line(coop: &mut Coop, now: f32) {
    let r = &mut coop.repl;
    let Some(link) = coop.link.as_ref() else {
        // The solo baseline ([`PERF_ENV`]).
        let since = *r.perf.since.get_or_insert(now);
        if now - since >= PERF_EVERY {
            let f = &r.perf.frames;
            info!("replication perf: solo frame avg {:.2} ms p95 {:.2} p99 {:.2} ({} frames)", average(f), percentile(f, 0.95), percentile(f, 0.99), f.len());
            r.perf.frames.clear();
            r.perf.spent.clear();
            r.perf.since = Some(now);
        }
        return;
    };
    let since = *r.perf.since.get_or_insert(now);
    let span = now - since;
    if span < PERF_EVERY {
        return;
    }
    let traffic = link.traffic();
    let rate = |id: u8, f: fn(&net::Traffic) -> u64, t: &net::Traffic| {
        let before = r.perf.traffic.get(&id).map_or(0, f);
        (f(t).saturating_sub(before)) as f32 / span / 1024.0
    };
    let frames = &r.perf.frames;
    let (avg, p95, p99) = (average(frames), percentile(frames, 0.95), percentile(frames, 0.99));
    let (spent_avg, spent_max) = (average(&r.perf.spent), r.perf.spent.iter().copied().fold(0.0, f32::max));
    let mut line = format!(
        "replication perf: {} frame avg {avg:.2} ms p95 {p95:.2} p99 {p99:.2} ({} frames); replication {spent_avg:.3} ms/frame (max {spent_max:.2})",
        if link.is_host() { "host" } else { "guest" },
        frames.len()
    );
    if link.is_host() {
        for t in &traffic {
            line += &format!(
                "; player {}: sent {:.2} KB/s heard {:.2} KB/s, area {} refs, actors {}, changes {}, pending {}, resent {}",
                t.id + 1,
                rate(t.id, |t| t.sent, t),
                rate(t.id, |t| t.heard, t),
                r.interest.get(&t.id).copied().unwrap_or(0),
                r.host_npcs.len(),
                r.changes_sent.get(&t.id).copied().unwrap_or(0),
                t.pending,
                t.resent
            );
        }
        let (moves_applied, moves_refused) = super::loot::counts(&r.loot);
        line += &format!("; desyncs {} (first digests' corrections {}), effects {}, players' drops {}, shared loot moves {moves_applied} applied {moves_refused} refused", r.desyncs, r.start_fixes, r.effects_sent, r.loose);
    } else if let Some(t) = traffic.first() {
        line += &format!(
            "; from host: heard {:.2} KB/s sent {:.2} KB/s, changes {} (corrections {}), poses {:.0}/s, snapshot lag avg {:.0} ms p95 {:.0} ms (over the lowest seen), effects {}, players' drops {}",
            rate(0, |t| t.heard, t),
            rate(0, |t| t.sent, t),
            r.applied,
            r.corrections,
            r.poses_heard as f32 / span,
            average(&r.lag),
            percentile(&r.lag, 0.95),
            r.effects_played,
            r.loose
        );
        if !r.corrected.is_empty() {
            let mut most: Vec<((u32, u8), u64)> = r.corrected.drain().collect();
            most.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let top: Vec<String> = most.iter().take(3).map(|((id, c), n)| format!("{id:08X} {} x{n}", comp_name(*c))).collect();
            line += &format!("; most corrected since the last line: {}", top.join(", "));
        }
        r.poses_heard = 0;
        r.lag.clear();
    }
    info!("{line}");
    if std::env::var(HUD_ENV).is_ok_and(|v| v == "1") {
        coop.repl_hud = Some(line);
    }
    let r = &mut coop.repl;
    r.perf.traffic = traffic.into_iter().map(|t| (t.id, t)).collect();
    r.perf.frames.clear();
    r.perf.spent.clear();
    r.perf.since = Some(now);
}

/// The optional corner readout ([`HUD_ENV`]): the newest perf line, top right.
#[derive(Component)]
pub(super) struct ReplHud;

/// Whether `r` is a mine (a placed explosive the player's activation disarms,
/// `fnv_sim::World::activate`), whatever its state.
fn is_mine_ref(world: &fnv_sim::World, r: FormId) -> bool {
    let base = world.peek(r).map(|s| s.base).or_else(|| world.placed.get(r).map(|p| p.base));
    base.and_then(|b| world.forms.get(b)).is_some_and(|b| matches!(b.data, fnv_sim::forms::BaseData::Projectile { item: Some(_), .. }))
}

/// A mine of this world still lying armed: there and not taken away.
fn live_mine(world: &fnv_sim::World, r: FormId) -> bool {
    is_mine_ref(world, r) && world.peek(r).is_none_or(|s| !s.deleted()) && world.is_enabled(r).unwrap_or(false)
}

/// [design] Validate and consume the original reference before issuing any reward.
/// A refused request makes no change. A retry or a second guest sees a spent reference.
/// If the auto-pickup reply cannot be queued, leave the item in the host's world.
fn host_disarms(
    sim: &mut nvf_play::sim::SimState,
    refreshed: &mut Vec<u32>,
    guest: Option<&checks::Guest>,
    mine: FormId,
    pick_up: bool,
    send: impl FnOnce(repl::Trap) -> bool,
) -> checks::Verdict {
    if !live_mine(&sim.world, mine) {
        return Err(checks::why::TAKE_TARGET);
    }
    let g = guest.ok_or(checks::why::TAKE_TARGET)?;
    checks::disarmed(&checks::SimWorld { sim, combat: None, phys: None }, g, mine.0)?;
    let world = &mut sim.world;
    let placed_owner = world.placed.get(mine).and_then(|p| p.owner);
    let state = world.get(mine).map_err(|_| checks::why::TAKE_TARGET)?;
    let (base, cell, pos, rot) = (state.base, state.cell, state.pos, state.rot);
    // Stand-ins belong to this session only. Keep persistent plugin ownership.
    let owner = state.extra.owner.or(placed_owner).filter(|o| *o != FormId::PLAYER_REF && !o.is_dynamic());
    let item = world.forms.get(base).and_then(|b| match &b.data {
        fnv_sim::forms::BaseData::Projectile { item, .. } => *item,
        _ => None,
    }).ok_or(checks::why::TAKE_TARGET)?;
    if world.forms.sig(item).is_none() {
        return Err(checks::why::TAKE_TARGET);
    }
    world.set_deleted(mine, true).map_err(|_| checks::why::TAKE_TARGET)?;
    refreshed.push(mine.0);
    let grant = repl::Trap::Disarmed {
        reference: mine.0,
        item: if pick_up { item.0 } else { 0 },
        owner: if pick_up { owner.map_or(0, |o| o.0) } else { 0 },
    };
    let queued = send(grant);
    if pick_up && queued {
        return Ok(());
    }
    let left = world.place(item, cell, pos, rot, 1).map_err(|_| checks::why::TAKE_TARGET)?;
    let reward = world.get(left).map_err(|_| checks::why::TAKE_TARGET)?;
    reward.extra.owner = owner;
    reward.player_drop = true;
    refreshed.push(left.0);
    info!("replication: disarmed {mine} left one item {left} in the host's world");
    Ok(())
}

/// The host's: every body part gone here goes to the guests (`Effect::Dismember`).
pub(super) fn dismember_out(mut coop: ResMut<Coop>, mut gone: MessageReader<nvf_play::dismember::Dismembered>) {
    let host = coop.link.as_ref().is_some_and(|l| l.is_host()) && coop.peers.values().any(|p| !p.lost);
    for d in gone.read() {
        if host {
            info!("replication: {:#010X} lost part {} ({}): the guests see it too", d.form_id, d.part, if d.exploded { "exploded" } else { "severed" });
            coop.repl.dismembered.push(Effect::Dismember { actor: d.form_id, data: d.data.0, part: d.part as u16, location: d.location, exploded: d.exploded, point: d.point, dir: d.dir });
        }
    }
}

/// A guest's: the host's gone body parts, taken off here (the game's record, read by
/// IsLimbGone) and drawn as the host's were (`crate::dismember`).
pub(super) fn dismember_in(mut coop: ResMut<Coop>, mut script: Option<ResMut<nvf_play::script::ScriptState>>, mut out: MessageWriter<nvf_play::dismember::Dismembered>) {
    if coop.repl.dismembered.is_empty() || coop.link.as_ref().is_none_or(|l| l.is_host()) {
        return;
    }
    let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) else { return };
    for e in std::mem::take(&mut coop.repl.dismembered) {
        let Effect::Dismember { actor, data, part, location, exploded, point, dir } = e else { continue };
        // Once: a digest may send it again.
        if g.dismember(FormId(actor), &[(location, exploded)], None).is_empty() {
            continue;
        }
        info!("replication: the host's {actor:#010X} lost part {part} ({}): taken off here too", if exploded { "exploded" } else { "severed" });
        out.write(nvf_play::dismember::Dismembered { form_id: actor, data: FormId(data), part: usize::from(part), location, exploded, point, dir, dressing: false });
    }
}

/// A blast this game's simulation makes (`shared`: any but a destructible's stage blast)
/// is shown and heard in the other players' games too, caused or not, a placed mine's
/// included (it goes off in the host's world alone). A
/// projectile exists only in its shooter's game (the others see the muzzle flash alone), and
/// a guest runs no world scripts, so the host's scripted blasts (an artillery barrage)
/// exist only there: each such blast has one source and nothing is shown twice [design].
/// The host sends all of its own (its player's, its NPCs' and its scripts') to the guests
/// ([`Repl::blasts`]); a guest sends those its own player caused to the host, which shows
/// them and passes them on to the other guests, never back to the sender. Their damage
/// already reaches the host as hits, so only the look and the sound go. What each game
/// sets off by itself as before (a destructible's stage blast, gas) does not go,
/// and neither does a body part's own blast (`gore`: it goes as its part does,
/// `Effect::Dismember`) or one [`blasts_in`] showed (`remote`).
pub(super) fn blasts_out(mut coop: ResMut<Coop>, mut booms: MessageReader<nvf_play::combat::ExplosionFx>) {
    let Some(link) = coop.link.as_ref() else {
        booms.clear();
        return;
    };
    let host = link.is_host();
    // With the guest whose stand-in caused it, if one did (a guest's Meltdown): the blast
    // follows that guest's place, and goes to it too.
    let sent: Vec<(Option<u8>, Blast)> = booms
        .read()
        .filter(|b| blast_goes(host, b.gore, b.remote, b.shared, b.own))
        .map(|b| (b.cause.and_then(|c| coop.peers.iter().find(|(_, p)| p.actor == Some(c)).map(|(&id, _)| id)), Blast { explosion: b.explosion.0, pos: b.point, look: wire_look(b.look) }))
        .collect();
    if sent.is_empty() {
        return;
    }
    if host {
        if coop.peers.values().any(|p| !p.lost) {
            coop.repl.blasts.extend(sent.into_iter().map(|(by, b)| (None, by, b)));
        }
    } else if let Some(link) = coop.link.as_ref() {
        for (_, b) in sent {
            let _ = link.send_reliable(None, repl::pack_blast(&b));
        }
    }
}

/// Whether this game sends a blast on (see [`blasts_out`]): `host`, and its
/// [`ExplosionFx`](nvf_play::combat::ExplosionFx) `gore`, `remote`, `shared`, `own`.
/// A guest sends only those its own player caused (its water splash too: it carries its
/// blast's `own`).
fn blast_goes(host: bool, gore: bool, remote: bool, shared: bool, own: bool) -> bool {
    shared && !gore && !remote && (host || own)
}

/// The impacts this game showed ([`nvf_play::combat::CombatStats::shared_impacts`]) go to the
/// other players' games, which show and sound them where they struck. Each game decides its
/// own shots, so an impact has one source and nothing is shown twice [design]: the host
/// sends those it showed of its player's and its NPCs' shots, but not where a flight it sends
/// whole landed ([`shots_out`]: the guests draw that landing themselves) nor a guest's
/// stand-in's (that guest showed its own, and sends it); a guest sends those its own player's
/// shots made, to the host, which shows them and passes them on to the other guests in sight
/// of them, never back to the sender ([`impact_goes`]). Their damage already reaches the host as hits, so only
/// the spark, decal, blood and sound go. The queue is kept only in a session that has
/// someone to send to, and is bounded.
pub(super) fn impacts_out(mut coop: ResMut<Coop>, mut stats: ResMut<nvf_play::combat::CombatStats>) {
    let host = coop.link.as_ref().map(|l| l.is_host());
    let sharing = match host {
        Some(true) => coop.peers.values().any(|p| !p.lost),
        Some(false) => true,
        None => false,
    };
    if !sharing {
        stats.shared_impacts = None;
        return;
    }
    if stats.shared_impacts.is_none() {
        stats.shared_impacts = Some(Vec::new());
    }
    let host = host == Some(true);
    let theirs: Vec<u32> = if host { coop.peers.values().filter_map(|p| p.actor.map(|a| a.0)).collect() } else { Vec::new() };
    let shared = stats.take_shared_impacts();
    for i in shared.into_iter().filter(|s| impact_goes(host, s.fx.shooter.0, s.flown, &theirs)).filter_map(|s| wire_impact(s.fx)) {
        if host {
            coop.repl.impacts.push((None, i));
        } else if let Some(link) = coop.link.as_ref() {
            let _ = link.send_reliable(None, repl::pack_impact(&i));
        }
    }
}

/// Whether this game sends on an impact of `shooter`'s shot (see [`impacts_out`]); `flown`:
/// it is where a flight sent whole landed ([`nvf_play::combat::SharedImpact::flown`]);
/// `theirs`: the guests' stand-ins' references (the host's).
fn impact_goes(host: bool, shooter: u32, flown: bool, theirs: &[u32]) -> bool {
    if host {
        !flown && !theirs.contains(&shooter)
    } else {
        shooter == FormId::PLAYER_REF.0
    }
}

/// An impact as the item carries it (None: its place or its normal is not one the wire
/// takes).
fn wire_impact(fx: nvf_play::combat::ImpactFx) -> Option<Impact> {
    let len = fx.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !fx.point.iter().all(|v| v.is_finite()) || !(0.9..=1.1).contains(&len) {
        return None;
    }
    let flags = if fx.no_spray { Impact::NO_SPRAY } else { 0 } | if fx.no_decal { Impact::NO_DECAL } else { 0 };
    Some(Impact { ipct: fx.impact.0, pos: fx.point, normal: fx.normal, actor: fx.actor.unwrap_or(0), flags })
}

/// The impacts the other players' games sent: shown and sounded as this game's own are, with
/// no shooter (nobody here fired, so no detection event). Not stored: they go on while the
/// game is in play and are dropped with their message otherwise.
pub(super) fn impacts_in(mut coop: ResMut<Coop>, mut shown: MessageWriter<nvf_play::combat::RemoteImpact>) {
    for i in std::mem::take(&mut coop.repl.impacts_in) {
        shown.write(nvf_play::combat::RemoteImpact {
            impact: FormId(i.ipct),
            point: i.pos,
            normal: i.normal,
            actor: Some(i.actor).filter(|a| *a != 0),
            no_spray: i.flags & Impact::NO_SPRAY != 0,
            no_decal: i.flags & Impact::NO_DECAL != 0,
        });
    }
}

/// How an explosion is drawn, as the item carries it (every look goes, the water's thrown-up
/// surface as any other).
fn wire_look(look: nvf_play::combat::ExplosionLook) -> u8 {
    use nvf_play::combat::ExplosionLook;
    match look {
        ExplosionLook::Own => Blast::OWN,
        ExplosionLook::Hidden => Blast::HIDDEN,
        ExplosionLook::WaterSurface => Blast::SURFACE,
    }
}

/// The explosions the other players' games sent: shown as this game's own are (the model,
/// the light, the screen effect, the shake, what it throws up from the ground)
/// and heard at the place, without a blast's
/// damage (that is the host's world's, and came as hits).
pub(super) fn blasts_in(
    mut coop: ResMut<Coop>,
    sfx: Option<Res<nvf_play::sfx::Sfx>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut impacts: MessageWriter<nvf_play::combat::RemoteImpact>,
    mut booms: MessageWriter<nvf_play::combat::ExplosionFx>,
    mut sounds: MessageWriter<nvf_play::sfx::PlaySound>,
) {
    use nvf_play::combat::ExplosionLook;
    for b in std::mem::take(&mut coop.repl.blasts_in) {
        let look = match b.look {
            Blast::HIDDEN => ExplosionLook::Hidden,
            Blast::SURFACE => ExplosionLook::WaterSurface,
            _ => ExplosionLook::Own,
        };
        let id = FormId(b.explosion);
        debug!("replication: an explosion {id} went off at {:?} in another game: shown and heard here", b.pos);
        booms.write(nvf_play::combat::ExplosionFx { explosion: id, point: b.pos, cause: None, normal: None, look, gore: false, shared: false, own: false, remote: true });
        if let Some(e) = sfx.as_deref().and_then(|s| s.forms.explosions.get(&id)) {
            for sound in e.sound_1.into_iter().chain(e.sound_2) {
                sounds.write(nvf_play::sfx::PlaySound { sound, at: Some(b.pos) });
            }
            // The dirt it throws up, on this game's own ground; none where it throws up water.
            let (ExplosionLook::Own, Some(p), Some(s), Some(set)) = (look, phys.as_deref_mut(), sfx.as_deref(), e.impact_dataset) else { continue };
            if let Some(hit) = nvf_play::combat::RemoteImpact::blast_ground(p, s, set, b.pos) {
                debug!("replication: explosion {id} of another game strikes the ground here at {:?}: impact {}", hit.point, hit.impact);
                impacts.write(hit);
            }
        }
    }
}

/// Shots waiting to be drawn here at most (a guest's); the rest are not kept [design].
const SHOTS_IN_MAX: usize = 64;

/// The host's: the shots that left in this game ([`nvf_play::combat::Combat::take_launched`]:
/// flames, sprays, beams and flying rounds) to send on to the guests, no more often than
/// [`repl::SHOT_GAP`] for one shooter and projectile ([`shots_for`]). A projectile exists only in its
/// shooter's game, so a guest saw the muzzle flash alone. A guest's own: nothing goes (its
/// shots reach the host as hits, and the other guests see them as a flash).
pub(super) fn shots_out(mut coop: ResMut<Coop>, combat: Option<ResMut<nvf_play::combat::Combat>>, time: Res<Time>) {
    let Some(mut combat) = combat else { return };
    let launched = combat.take_launched();
    let Some(link) = coop.link.as_ref() else { return };
    if launched.is_empty() || !link.is_host() || !coop.peers.values().any(|p| !p.lost) {
        return;
    }
    // A guest's stand-in fires in this world too: that guest has its shot already.
    let theirs: Vec<u32> = coop.peers.values().filter_map(|p| p.actor.map(|a| a.0)).collect();
    let coop = &mut *coop;
    let sent = shots_for(&launched, &theirs, &mut coop.repl.shot_gate, time.elapsed_secs(), std::time::Instant::now());
    coop.repl.shots.extend(sent);
}

/// The wire shots for the `launched` ones of this game: not a guest's stand-in's (`theirs`:
/// their references) and no faster than [`repl::SHOT_GAP`] a shooter and projectile.
fn shots_for(launched: &[nvf_play::combat::Launch], theirs: &[u32], gate: &mut ShotGate, now: f32, sampled: std::time::Instant) -> Vec<Shot> {
    launched
        .iter()
        .filter(|l| !theirs.contains(&l.shooter.0))
        .filter(|l| gate.allow(l.shooter.0, l.projectile.0, now))
        .map(|l| Shot { projectile: l.projectile.0, weapon: l.weapon.0, shooter: l.shooter.0, origin: l.at, dir: l.dir, age_ms: sampled.saturating_duration_since(l.started).as_millis().min(u128::from(Shot::AGE_MAX_MS)) as u16 })
        .collect()
}

/// A guest's: the shots the host sent, drawn here as this game's own flights would be
/// but for show only, with no hit and no damage ([`nvf_play::remote_shot`]); they land as
/// the weapon's impact where they meet the guest's world.
pub(super) fn shots_in(mut coop: ResMut<Coop>, combat: Option<ResMut<nvf_play::combat::Combat>>) {
    let shots = std::mem::take(&mut coop.repl.shots_in);
    let Some(mut combat) = combat else { return };
    for s in shots {
        combat.show_remote_shot(shot_remote(&s));
    }
}

/// The flight to start for a shot that came.
fn shot_remote(s: &Shot) -> nvf_play::remote_shot::Remote {
    nvf_play::remote_shot::Remote {
        projectile: FormId(s.projectile),
        weapon: FormId(s.weapon),
        shooter: FormId(s.shooter),
        origin: s.origin,
        dir: s.dir,
        lead: f32::from(s.age_ms.min(Shot::AGE_MAX_MS)) / 1000.0,
    }
}

/// The host's: each body at rest here (`crate::ragdoll::Ragdolls::rest`, not one still
/// falling) as a [`Value::Pose`], for the guests ([`corpses_in`]). Sent with the actors the
/// host draws or simulates (`host_side`), so a guest that comes by later gets it too.
pub(super) fn corpses_out(mut coop: ResMut<Coop>, ragdolls: Res<crate::ragdoll::Ragdolls>, time: Res<Time>, mut last: Local<f32>) {
    let coop = &mut *coop;
    if !coop.link.as_ref().is_some_and(|l| l.is_host()) || coop.peers.is_empty() {
        coop.repl.host_rest.clear();
        return;
    }
    // As often as the change log goes out (`TICK`).
    let now = time.elapsed_secs();
    if now - *last < TICK {
        return;
    }
    *last = now;
    let r = &mut coop.repl;
    r.host_rest.retain(|id, _| ragdolls.rest.contains_key(id) && !ragdolls.falling.contains(id));
    for (&id, rest) in ragdolls.rest.iter().filter(|(id, _)| !ragdolls.falling.contains(id) && **id != FormId::PLAYER_REF.0) {
        let pose = Value::Pose { bones: rest.iter().map(|b| b.as_ref().map(pose_bone)).collect() };
        if r.host_rest.get(&id) != Some(&pose) {
            r.host_rest.insert(id, pose);
        }
    }
}

/// A guest's: the host's bodies at rest, laid down here in the host's pose and at rest
/// (`crate::ragdoll::start` puts a body back asleep in its stored pose). A body that died
/// in sight here keeps its own fall; one drawn dead (the guest came by afterwards, or
/// drew it again) is put in the host's pose at once [observed: buckallobill, in game, FNV 1.4.0.525].
pub(super) fn corpses_in(
    mut coop: ResMut<Coop>,
    mut ragdolls: ResMut<crate::ragdoll::Ragdolls>,
    phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut corpses: Query<(&crate::limbs::ActorRig, &mut crate::ragdoll::Corpse)>,
) {
    if coop.repl.poses_in.is_empty() {
        return;
    }
    let mut phys = phys;
    for (id, bones) in std::mem::take(&mut coop.repl.poses_in) {
        let pose: Vec<Option<fnv_collide::Iso>> = bones.iter().map(|b| b.as_ref().map(iso_of_bone)).collect();
        let drawn = corpses.iter_mut().find(|(rig, _)| rig.reference == id);
        if let Some((_, mut c)) = drawn {
            if c.fell_here {
                continue;
            }
            if c.body_bones().len() != pose.len() {
                warn!("replication: the host's body {id:#010X} has {} ragdoll bodies, {} here: its pose is not used", pose.len(), c.body_bones().len());
                continue;
            }
            if c.live {
                if let Some(p) = phys.as_deref_mut() {
                    p.world.remove_ragdoll(id);
                }
                c.live = false;
            }
        }
        if ragdolls.rest.get(&id) == Some(&pose) {
            continue;
        }
        let at = pose.iter().flatten().next().map(|i| i.translation).unwrap_or_default();
        info!("replication: the host's body {id:#010X} lies at rest at ({:.0}, {:.0}, {:.0}): laid down here in its pose", at[0], at[1], at[2]);
        ragdolls.rest.insert(id, pose);
        ragdolls.falling.remove(&id);
    }
}

fn pose_bone(i: &fnv_collide::Iso) -> PoseBone {
    let r = &i.rotation;
    let m = Mat3::from_cols(Vec3::new(r[0], r[3], r[6]), Vec3::new(r[1], r[4], r[7]), Vec3::new(r[2], r[5], r[8]));
    let q = Quat::from_mat3(&m).normalize();
    PoseBone::new(i.translation, [q.x, q.y, q.z, q.w])
}

fn iso_of_bone(b: &PoseBone) -> fnv_collide::Iso {
    let [x, y, z, w] = b.quat();
    let m = Mat3::from_quat(Quat::from_xyzw(x, y, z, w));
    let (c0, c1, c2) = (m.x_axis, m.y_axis, m.z_axis);
    fnv_collide::Iso { translation: b.at, rotation: [c0.x, c1.x, c2.x, c0.y, c1.y, c2.y, c0.z, c1.z, c2.z] }
}

pub(super) fn hud(mut commands: Commands, mut coop: ResMut<Coop>, mut shown: Query<&mut Text, With<ReplHud>>) {
    let Some(line) = coop.repl_hud.take() else { return };
    let text = line.replace("; ", "\n");
    match shown.single_mut() {
        Ok(mut t) => t.0 = text,
        Err(_) => {
            commands.spawn((
                ReplHud,
                Text::new(text),
                TextFont { font_size: FontSize::Px(11.0), ..default() },
                TextColor(Color::srgba(1.0, 0.85, 0.5, 0.9)),
                Node { position_type: PositionType::Absolute, top: Val::Px(8.0), right: Val::Px(8.0), max_width: Val::Px(520.0), ..default() },
            ));
        }
    }
}

/// A replicated component's name, for the perf line.
fn comp_name(c: u8) -> &'static str {
    match c {
        comp::ENABLED => "enabled",
        comp::PLACE => "place",
        comp::OPEN => "open",
        comp::LOCK => "lock",
        comp::LIFE => "life",
        comp::LOOK => "look",
        comp::EXISTS => "exists",
        comp::ANIM => "anim",
        comp::ITEM => "item",
        comp::DESTROYED => "destroyed",
        comp::HEALTH => "health",
        _ => "?",
    }
}

/// A blast is shown to the players within this many units of it (like a guest's area).
const BLAST_SIGHT: f32 = REACH;

/// Whether `b` went off within [`BLAST_SIGHT`] of `feet`.
fn near_blast(b: &Blast, feet: [f32; 3]) -> bool {
    near_point(b.pos, feet)
}

/// Whether `pos` is within [`BLAST_SIGHT`] of `feet`.
fn near_point(pos: [f32; 3], feet: [f32; 3]) -> bool {
    (0..3).map(|i| (pos[i] - feet[i]).powi(2)).sum::<f32>() <= BLAST_SIGHT * BLAST_SIGHT
}

/// The place a blast went off in, for [`blast_audience`]: its sender's (`from`, a guest),
/// else that of the guest whose stand-in caused it (`by`: a guest's Meltdown goes off at
/// the guest's kill, wherever the host is), else the host's (`host_at`).
fn blast_place(from: Option<u8>, by: Option<u8>, host_at: Option<Place>, guests: &[GuestAt]) -> Option<Place> {
    match from.or(by) {
        Some(g) => guests.iter().find(|x| x.0 == g).map(|x| x.1),
        None => host_at,
    }
}

/// The guests an explosion `b` that went off in `at` (the sender's place; None: not
/// known, so to nobody: a flash missed beats one in the wrong cell) is sent to: not the
/// one it came from (`from`), in that place and within sight of it. The place is the
/// sender's, not the blast's own cell: a blast far from the host's player in another cell
/// is taken to be in the host's [design].
fn blast_audience(b: &Blast, from: Option<u8>, at: Option<Place>, guests: &[GuestAt]) -> Vec<u8> {
    impact_audience(b.pos, from, at, guests)
}

/// The same for anything that took place at `pos` (a blast, an impact).
fn impact_audience(pos: [f32; 3], from: Option<u8>, at: Option<Place>, guests: &[GuestAt]) -> Vec<u8> {
    let Some(at) = at else { return Vec::new() };
    guests.iter().filter(|g| Some(g.0) != from && g.1 == at && near_point(pos, g.2)).map(|g| g.0).collect()
}

/// The guests a shot that left the host's game in `at` (None: not known, so to nobody) is
/// sent to: those in that place and within sight of where it left [design: as a blast's].
fn shot_audience(s: &Shot, at: Option<Place>, guests: &[GuestAt]) -> Vec<u8> {
    let Some(at) = at else { return Vec::new() };
    guests.iter().filter(|g| g.1 == at && (0..3).map(|i| (s.origin[i] - g.2[i]).powi(2)).sum::<f32>() <= BLAST_SIGHT * BLAST_SIGHT).map(|g| g.0).collect()
}

/// A guest, where it is: its id, place, feet and yaw.
type GuestAt = (u8, Place, [f32; 3], f32);

/// The guests within [`fnv_game::coop::STORY_NEAR`] units of where the host stood (same
/// place), and the others. No place known for the host: every guest is near (as before).
fn near_guests(host: Option<(Place, [f32; 3])>, guests: &[(u8, Place, [f32; 3], f32)]) -> (Vec<u8>, Vec<u8>) {
    let near = |place: Place, feet: [f32; 3]| {
        host.is_none_or(|(hp, hf)| hp == place && (0..3).map(|i| (feet[i] - hf[i]).powi(2)).sum::<f32>() <= fnv_game::coop::STORY_NEAR * fnv_game::coop::STORY_NEAR)
    };
    let (n, f): (Vec<&GuestAt>, Vec<_>) = guests.iter().partition(|g| near(g.1, g.2));
    (n.iter().map(|g| g.0).collect(), f.iter().map(|g| g.0).collect())
}

/// Of the guests out of sight of the host's old spot (`far`), those in the place the host
/// stood in (the ones it can have left behind, the only ones a move can strand) and those
/// in another place (never with it). No place known for the host: all are with it.
fn left_with_host(host: Option<(Place, [f32; 3])>, far: Vec<u8>, guests: &[GuestAt]) -> (Vec<u8>, Vec<u8>) {
    far.into_iter().partition(|id| host.is_none_or(|(hp, _)| guests.iter().find(|g| g.0 == *id).is_some_and(|g| g.1 == hp)))
}

/// Whether a guest reporting `place` and `feet` is at the summon's spot: in its place and
/// within [`fnv_game::coop::STORY_NEAR`] units of it. The place alone is not enough: a
/// worldspace is the whole outdoors, so a guest summoned within it still reports its old
/// feet on the next frame.
fn has_arrived(summon: &Effect, place: Place, feet: [f32; 3]) -> bool {
    match summon {
        Effect::Summon { interior, world, pos, .. } => {
            place == summon_place(*interior, *world) && (0..3).map(|i| (feet[i] - pos[i]).powi(2)).sum::<f32>() <= fnv_game::coop::STORY_NEAR * fnv_game::coop::STORY_NEAR
        }
        _ => false,
    }
}

/// The place a summon names.
fn summon_place(interior: u32, world: u32) -> Place {
    if interior != 0 { Place::Interior(interior) } else { Place::Exterior(world) }
}

/// The guests as the host should place them: one summoned within [`SUMMON_SETTLE`] seconds
/// that has not yet been seen at the summon's place (`arrived`) is at the summon's place,
/// not the place it still reports while it loads (once there, it reports its own), so a second
/// scripted move in that time takes it along from where it is going, not leaves it behind
/// (the host at C, the guest alone at B).
fn settled_guests(guests: &[GuestAt], summoned: &HashMap<u8, (f32, Effect)>, arrived: &BTreeSet<u8>, now: f32) -> Vec<GuestAt> {
    guests
        .iter()
        .map(|&(id, place, feet, yaw)| match summoned.get(&id) {
            Some((at, Effect::Summon { interior, world, pos, yaw })) if now - at < SUMMON_SETTLE && !arrived.contains(&id) => {
                (id, summon_place(*interior, *world), *pos, *yaw)
            }
            _ => (id, place, feet, yaw),
        })
        .collect()
}

/// A player's place as the nav graph names it.
fn nav_place(place: Place, feet: [f32; 3]) -> fnv_nav::Place {
    let space = match place {
        Place::Interior(c) => fnv_nav::Space::Interior(c),
        Place::Exterior(w) => fnv_nav::Space::World(w),
    };
    fnv_nav::Place { space, pos: feet }
}

/// Whether a player at `from` has no walkable way to `to` (#5364): the nav graph's door
/// search with its ledges, through the doors standing open and those out of the world, and
/// not through a locked door (a guest's keys are not known here: with one it carries, it
/// is taken along where it could have walked) [design]. Only a search that looked
/// everywhere it could go counts (`Unreachable`); no navmesh near either end, or a search
/// cut short, says nothing, and that guest stays where it is.
fn no_way(graph: &fnv_nav::NavGraph, world: &fnv_sim::World, from: fnv_nav::Place, to: fnv_nav::Place) -> bool {
    let mut params = fnv_nav::PathParams { opens_doors: true, ledges: true, ..Default::default() };
    params.open_doors = world.changed().filter(|(_, s)| s.open).map(|(id, _)| id.0).collect();
    // A locked door out of the world stands in no one's way (the pilot's rule, pilot.rs).
    let gone: Vec<u32> = graph.door_locks.keys().copied().filter(|&d| world.peek(FormId(d)).is_some_and(|s| !s.enabled())).collect();
    params.owned_doors.extend(gone.iter().copied());
    params.open_doors.extend(gone);
    matches!(graph.find_path(from, to, &params), Err(fnv_nav::PathError::Unreachable { .. }))
}

/// A guest's game takes the host's word on `actor`'s Health (`Value::Health`: now, full, DT,
/// DR, whether it fights this guest's player); a full value of 0 is the host's "no longer
/// hurt": the guest's own reading stands again.
fn set_vitals(g: &mut fnv_game::Game, actor: FormId, (health, full, dt, dr, fighting): (f32, f32, f32, f32, bool)) {
    if full > 0.0 {
        g.coop_vitals.insert(actor, fnv_game::CoopVitals { health, full, dt, dr, fighting });
    } else {
        g.coop_vitals.remove(&actor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn npc(reference: u32, flags: u8, attacks: u8) -> NpcState {
        NpcState { reference, feet: [0.0; 3], heading: 0.0, pitch: 0.0, flags, weapon: 0, attacks, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 }
    }

    /// A fighter standing still is told as often as one on the move, so the guest does not
    /// fall behind it; out of reach, or at peace, it is only kept alive (#6393).
    #[test]
    fn a_fighter_standing_still_is_sent_at_the_top_rate() {
        assert_eq!(sent_again(true, 500.0), 1.0 / repl::FIGHT_HZ);
        assert_eq!(sent_again(true, repl::FIGHT_REACH + 1.0), KEEP_ALIVE);
        assert_eq!(sent_again(false, 500.0), KEEP_ALIVE);
    }

    /// An NPC is in a fight while it aims, and for a moment after its attack counter
    /// moves; a dead one, or a first sighting of a counter, is not (#6393).
    #[test]
    fn an_npc_that_aims_or_just_attacked_is_in_a_fight() {
        let mut seen = HashMap::new();
        let still = npc(1, 0, 3);
        note_attacks(&mut seen, std::slice::from_ref(&still), 10.0);
        assert!(!fighting(&seen, &still, 10.0), "a first count is no attack");
        assert!(fighting(&seen, &npc(1, npc_flag::AIMING, 3), 10.0), "aiming");
        assert!(!fighting(&seen, &npc(1, npc_flag::AIMING | npc_flag::DEAD, 3), 10.0), "dead");
        // Its counter moves: in a fight for FIGHT_HOLD, then not.
        let hit = npc(1, 0, 4);
        note_attacks(&mut seen, std::slice::from_ref(&hit), 20.0);
        assert!(fighting(&seen, &hit, 20.5));
        assert!(!fighting(&seen, &hit, 20.0 + FIGHT_HOLD + 0.1));
        // One no longer drawn is forgotten.
        note_attacks(&mut seen, &[], 30.0);
        assert!(seen.is_empty());
    }

    #[test]
    fn an_actor_near_a_far_guest_is_in_its_area() {
        let place = Place::Exterior(1);
        let pos = [80_100.0, 0.0, 0.0];
        assert!(actor_in_area(1, pos, place, [80_000.0, 0.0, 0.0]));
        assert!(!actor_in_area(1, pos, place, [0.0; 3]));
        assert!(!actor_in_area(1, pos, Place::Interior(2), pos));
    }

    #[test]
    fn a_guest_that_teleports_gets_its_new_area_again() {
        let mut r = Repl::default();
        let place = Place::Exterior(1);
        r.refresh_actor_area(1, place, [100.0, 100.0, 0.0]);
        r.poses.entry(1).or_default().insert(9, SentActor {
            at: 0.0,
            pose: ActorPose { reference: 9, feet: [500.0, 100.0, 0.0], heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 },
            left: None,
        });
        r.refresh_actor_area(1, place, [110.0, 100.0, 0.0]);
        assert!(r.poses[&1].contains_key(&9));
        r.refresh_actor_area(1, place, [800.0, 100.0, 0.0]);
        assert!(!r.poses.contains_key(&1));
        assert!(actor_in_area(1, [500.0, 100.0, 0.0], place, [800.0, 100.0, 0.0]));
        let last = Some((place, [100.0, 100.0, 0.0]));
        assert!(area_changed(last, Place::Interior(2), [100.0, 100.0, 0.0]));
        assert!(area_changed(last, place, [100.0, -1.0, 0.0]));
    }

    fn placed_in(id: u32, cell: u32, disabled: bool, parent: Option<u32>) -> fnv_sim::refs::PlacedRef {
        fnv_sim::refs::PlacedRef {
            id: FormId(id), sig: *b"REFR", edid: None, base: FormId(0x1F), cell: Some(FormId(cell)), stored_in: None, plugin: 0,
            flags: if disabled { fnv_sim::refs::FLAG_INITIALLY_DISABLED } else { 0 },
            in_persistent_group: false, pos: [0.0; 3], rot: [0.0; 3], scale: None, count: None, ammo: None,
            health: None, owner: None, lock: None, teleport: None,
            enable_parent: parent.map(|p| fnv_sim::refs::EnableParent { reference: FormId(p), opposite: false, pop_in: false }), linked: None,
            patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
            open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
        }
    }

    /// The host's sweep for a guest at `place`, as `host_side` makes it, applied to the
    /// guest's world as `guest_side` applies the enabled flags.
    fn sweep_to_guest(host: &fnv_sim::World, guest: &mut fnv_sim::World, shadow: &mut Shadow, forced: &BTreeSet<u32>, place: Place) {
        let children = crate::coop::enable_children(host.placed);
        let area: Vec<FormId> = host.changed().map(|(k, _)| k).filter(|&k| k != FormId::PLAYER_REF && in_area_or_enabling(host, &children, k, place, [0.0; 3])).collect();
        for c in guest_changes(shadow, &area, forced, |rf| world_values(host, rf, false), |rf, v| is_authored(host, rf, v)) {
            if let Value::Enabled { enabled, .. } = c.value {
                guest.set_enabled(FormId(c.reference), enabled).unwrap();
            }
        }
    }

    /// Issue #7743: Wild Wasteland's items follow one enabler, Initially Disabled and placed
    /// far from them, that the trait's quest script enables [documented:
    /// docs/spec-notes/dead-on-spawn.md §5.3]. The host has the trait, the guest has not:
    /// the guest, in the item's cell, is sent the host's enabled enabler, so the item is
    /// there for it too (before, only what stood in the guest's area went, and the item
    /// stayed disabled). The other way round, a guest whose own game enabled its enabler
    /// while the host's has not names it in its digest, and is sent the host's flag.
    #[test]
    fn the_hosts_wild_wasteland_enabler_reaches_a_guest_in_the_items_cell() {
        const ITEM_CELL: u32 = 0x0010_0100;
        const ENABLER_CELL: u32 = 0x0010_0200;
        const ENABLER: u32 = 0x000E_D563;
        const SKELETON: u32 = 0x000E_D565;
        const UNDER_SKELETON: u32 = 0x0010_0003;
        let mut table = fnv_sim::RefTable::default();
        for p in [placed_in(ENABLER, ENABLER_CELL, true, None), placed_in(SKELETON, ITEM_CELL, false, Some(ENABLER)), placed_in(UNDER_SKELETON, ITEM_CELL, false, Some(SKELETON))] {
            table.refs.insert(p.id, p);
        }
        // Leaked: `enable_children` keeps the first table it reads by its address.
        let table: &'static fnv_sim::RefTable = Box::leak(Box::new(table));
        let forms = fnv_sim::FormStore::default();
        let here = Place::Interior(ITEM_CELL);
        let children = crate::coop::enable_children(table);

        // The host has the trait: its quest script enabled the enabler.
        let mut host = fnv_sim::World::new(&forms, table, Default::default());
        host.set_enabled(FormId(ENABLER), true).unwrap();
        assert!(host.is_enabled(FormId(SKELETON)).unwrap() && host.is_enabled(FormId(UNDER_SKELETON)).unwrap());
        assert!(!in_area(&host, FormId(ENABLER), here, [0.0; 3]), "the enabler stands elsewhere");
        assert!(in_area_or_enabling(&host, &children, FormId(ENABLER), here, [0.0; 3]), "it enables what is here");
        assert!(!in_area_or_enabling(&host, &children, FormId(ENABLER), Place::Interior(0x0010_0300), [0.0; 3]), "nothing it enables is there");

        // The guest has not.
        let mut guest = fnv_sim::World::new(&forms, table, Default::default());
        assert!(!guest.is_enabled(FormId(SKELETON)).unwrap());
        let mut shadow = Shadow::default();
        sweep_to_guest(&host, &mut guest, &mut shadow, &BTreeSet::new(), here);
        assert!(guest.is_enabled(FormId(SKELETON)).unwrap(), "the host's Wild Wasteland item is there for the guest");
        assert!(guest.is_enabled(FormId(UNDER_SKELETON)).unwrap(), "and what follows it");

        // The other way round: the guest has the trait, the host has not.
        let host = fnv_sim::World::new(&forms, table, Default::default());
        let mut guest = fnv_sim::World::new(&forms, table, Default::default());
        guest.set_enabled(FormId(ENABLER), true).unwrap();
        let digest: Vec<(u32, u32)> = guest
            .changed()
            .map(|(k, _)| k)
            .filter(|&k| in_area_or_enabling(&guest, &children, k, here, [0.0; 3]))
            .filter_map(|k| world_values(&guest, k, false).map(|v| (k.0, repl::digest_of(&v))))
            .collect();
        assert_eq!(digest.iter().map(|d| d.0).collect::<Vec<_>>(), vec![ENABLER], "the guest's digest names its enabler");
        let forced: BTreeSet<u32> = out_of_step(&digest, &HashMap::new(), 0.0, |rf| world_values(&host, rf, false)).into_iter().map(|(r, _)| r).collect();
        assert_eq!(forced, BTreeSet::from([ENABLER]));
        let mut shadow = Shadow::default();
        sweep_to_guest(&host, &mut guest, &mut shadow, &forced, here);
        assert!(!guest.is_enabled(FormId(SKELETON)).unwrap(), "the host's world has no Wild Wasteland item here");
    }

    fn hurt(target: Option<u32>) -> Vitals {
        Vitals { cur: 40.0, full: 100.0, dt: 12.0, dr: 0.0, target }
    }

    /// A hurt NPC goes with its Health and whether it fights THIS guest's stand-in; one
    /// never hurt goes with nothing; one healed goes once as "forget it".
    #[test]
    fn a_hurt_npcs_health_goes_with_whom_it_fights_and_a_healed_one_is_forgotten() {
        let (one, two) = (Some(FormId(0xA1)), Some(FormId(0xA2)));
        let v = hurt(Some(0xA1));
        assert_eq!(health_value(Some(&v), one, None, false), Some(Value::Health { cur: 40.0, full: 100.0, dt: 12.0, dr: 0.0, fighting: true }), "fights guest one's stand-in");
        assert_eq!(health_value(Some(&v), two, None, false), Some(Value::Health { cur: 40.0, full: 100.0, dt: 12.0, dr: 0.0, fighting: false }), "...not guest two's");
        assert!(matches!(health_value(Some(&hurt(None)), one, None, false), Some(Value::Health { fighting: false, .. })), "out of combat");
        assert!(matches!(health_value(Some(&v), None, None, false), Some(Value::Health { fighting: false, .. })), "a guest with no stand-in yet");
        assert_eq!(health_value(None, one, None, false), None, "never hurt: nothing is sent");
        let sent = health_value(Some(&v), one, None, false).unwrap();
        let forget = health_value(None, one, Some(&sent), false).unwrap();
        assert!(matches!(forget, Value::Health { full, .. } if full == 0.0), "healed: forget it");
        assert_eq!(health_value(None, one, Some(&forget), false), None, "...once");
        // Through the shadow: sent when it changes, not again while it holds.
        let mut shadow = Shadow::default();
        assert!(shadow.take(7, &sent) && !shadow.take(7, &sent));
    }

    /// A desync resend drops what the guest was last sent (`Shadow::forget`), so the
    /// resend carries the actor's current Health, or the forget when it is healed, as the
    /// guest's own copy may hold the old one.
    #[test]
    fn a_desync_resend_carries_the_current_health_or_its_absence() {
        let one = Some(FormId(0xA1));
        let v = hurt(None);
        let mut shadow = Shadow::default();
        let sent = health_value(Some(&v), one, None, false).unwrap();
        assert!(shadow.take(7, &sent));
        // Healed before the next tick, then the guest desyncs: the shadow is dropped.
        shadow.forget(7);
        assert_eq!(shadow.of(7).count(), 0);
        let resend = health_value(None, one, shadow.of(7).find(|s| s.comp() == comp::HEALTH), true);
        assert!(matches!(resend, Some(Value::Health { full, .. }) if full == 0.0), "healed: the resend forgets it");
        // Still hurt: the resend carries it again, as the shadow no longer holds it.
        assert_eq!(health_value(Some(&v), one, None, true), Some(sent.clone()));
        assert!(shadow.take(7, &sent), "goes again through the dropped shadow");
        // No resend, never hurt: nothing.
        assert_eq!(health_value(None, one, None, false), None);
    }

    /// A hurt actor that leaves the host's list is forgotten by the guest; one still
    /// drawn, one never hurt or one already forgotten is not.
    #[test]
    fn a_hurt_actor_leaving_the_hosts_list_is_forgotten_by_the_guest() {
        let mut shadow = Shadow::default();
        let hurt_v = health_value(Some(&hurt(None)), None, None, false).unwrap();
        assert!(shadow.take(1, &hurt_v) && shadow.take(2, &hurt_v));
        assert!(shadow.take(3, &Value::Life { dead: false }));
        let drawn: HashSet<u32> = [1].into_iter().collect();
        let gone = gone_health(&shadow, &drawn);
        assert_eq!(gone.len(), 1, "only the hurt one that is not drawn: {gone:?}");
        assert_eq!(gone[0].0, 2);
        assert!(matches!(gone[0].1, Value::Health { full, .. } if full == 0.0));
        assert!(shadow.take(2, &gone[0].1));
        assert!(gone_health(&shadow, &drawn).is_empty(), "once");
    }

    /// After a Sync wipes the shadow, an actor that came back healed is told so: the guest
    /// still holds its old hurt Health.
    #[test]
    fn a_wiped_shadow_resends_the_forget_for_a_healed_actor() {
        let mut shadow = Shadow::default();
        let sent = health_value(Some(&hurt(None)), None, None, false).unwrap();
        assert!(shadow.take(5, &sent));
        shadow.forget(5);
        assert!(health_resend(false, &shadow, 5, true), "hurt once, nothing held now: send the current");
        let again = health_value(None, None, shadow.of(5).find(|s| s.comp() == comp::HEALTH), true);
        assert!(matches!(again, Some(Value::Health { full, .. }) if full == 0.0));
        assert!(shadow.take(5, &again.unwrap()));
        assert!(!health_resend(false, &shadow, 5, false), "forgotten: nothing more");
        assert!(health_resend(true, &shadow, 5, true), "forced, held");
        assert!(!health_resend(true, &shadow, 5, false), "forced, never sent hurt: no extra forget");
        assert!(!health_resend(false, &Shadow::default(), 6, false), "a new, never-hurt actor: nothing");
    }

    /// A killed actor keeps Health 0 on the guest; the unhurt send nothing.
    #[test]
    fn a_killed_actor_goes_with_health_zero() {
        assert_eq!(vitals_reading(false, false, 40.0, 100.0), Some(40.0), "hurt");
        assert_eq!(vitals_reading(false, false, 100.0, 100.0), None, "unhurt");
        assert_eq!(vitals_reading(true, true, 0.0, 100.0), Some(0.0), "hurt, then killed");
        assert_eq!(vitals_reading(true, false, 30.0, 100.0), Some(0.0), "killed between two readings");
        assert_eq!(vitals_reading(true, false, 100.0, 100.0), None, "a body never hurt: nothing");
        // Sent as full > 0 with cur 0, so the guest holds it as 0, not forgets it.
        let dead = Value::Health { cur: 0.0, full: 100.0, dt: 0.0, dr: 0.0, fighting: false };
        let mut shadow = Shadow::default();
        assert!(shadow.take(9, &dead));
        assert!(gone_health(&shadow, &[9].into_iter().collect()).is_empty());
    }

    /// The host's and a guest's worlds over one small set of forms: a mine projectile
    /// (`0x4300`) of an item (`0x433C`).
    const HOST_CLONE: u32 = 0x00FE_0018;

    fn two_worlds() -> (nvf_play::sim::SimState, nvf_play::sim::SimState) {
        use fnv_sim::forms::{BaseData, BaseForm, Item, ItemKind};
        let base = |id: u32, data: BaseData| BaseForm { id: FormId(id), sig: *b"MISC", edid: Some(format!("Edid{id:X}")), name: Some(format!("Name{id:X}")), script: None, prompt: None, voice_filter: false, data };
        let item = BaseData::Item(Item { kind: ItemKind::Weapon, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None });
        let mut forms = fnv_sim::FormStore::default();
        // A form numbered like a temporary clone: the host's `0x00FE0018` and a guest's own are not one form.
        forms.upsert_runtime_base(base(HOST_CLONE, BaseData::Activator));
        for b in [base(0x433C, item), base(0x4300, BaseData::Projectile { item: Some(FormId(0x433C)), can_be_disabled: true })] {
            forms.sigs.insert(b.id, b.sig);
            forms.bases.insert(b.id, b);
        }
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        (make(), make())
    }

    /// What the host's changes to `refs` do to a guest's world, in the order they are sent.
    fn send_to_guest(host: &nvf_play::sim::SimState, guest: &mut nvf_play::sim::SimState, refs: &[FormId]) {
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let bevy_world = bevy::ecs::world::World::new();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for &r in refs {
            let Some(values) = world_values(&host.world, r, false) else { continue };
            for value in values {
                super::apply(guest, &mut slow, &Change { reference: r.0, value }, None, &mut commands, false);
            }
        }
    }

    #[test]
    fn the_hosts_disarmed_mines_item_reaches_a_guest_which_can_take_it_and_the_mine_is_gone_there() {
        let (mut host, mut guest) = two_worlds();
        let (me, npc) = (FormId::PLAYER_REF, FormId(0x777));
        let mine = host.world.place(FormId(0x4300), Some(FormId(0x200)), [10.0, 20.0, 30.0], [0.0; 3], 1).unwrap();
        host.world.get(mine).unwrap().extra.owner = Some(npc);
        // The guest has the mine; then the host's player disarms it.
        send_to_guest(&host, &mut guest, &[mine]);
        assert!(guest.world.peek(mine).is_some_and(|s| !s.deleted()));
        let fnv_sim::world::Outcome::Disarmed { placed: Some(left), .. } = host.world.activate(me, mine).unwrap().outcome else { panic!("not disarmed") };
        send_to_guest(&host, &mut guest, &[mine, left]);
        assert!(guest.world.peek(mine).unwrap().deleted(), "the mine is gone from the guest's world");
        let lying = guest.world.peek(left).expect("the item lies in the guest's world too");
        assert_eq!((lying.base, lying.pos, lying.count, lying.deleted(), lying.player_drop), (FormId(0x433C), [10.0, 20.0, 30.0], 1, false, true));
        // The host's world keeps the owner; what the guest takes is the host's to check.
        assert_eq!(host.world.peek(left).unwrap().extra.owner, Some(npc));
        assert!(host.world.peek(left).unwrap().player_drop);
    }

    #[test]
    fn a_late_guest_is_told_a_mine_exists_before_it_is_told_the_mine_is_gone() {
        let (mut host, mut guest) = two_worlds();
        let mine = host.world.place(FormId(0x4300), Some(FormId(0x200)), [1.0, 2.0, 3.0], [0.0; 3], 1).unwrap();
        host.world.set_deleted(mine, true).unwrap();
        let values = world_values(&host.world, mine, false).unwrap();
        let (made, gone) = (values.iter().position(|v| matches!(v, Value::Exists { .. })), values.iter().position(|v| matches!(v, Value::Enabled { deleted: true, .. })));
        assert!(made.is_some() && made < gone, "{values:?}");
        // A guest that never had it ends with it made and gone, not made and live.
        send_to_guest(&host, &mut guest, &[mine]);
        assert!(guest.world.peek(mine).unwrap().deleted());
    }

    #[test]
    fn a_reference_of_the_hosts_temporary_clone_is_not_shared_with_a_guest() {
        let (mut host, mut guest) = two_worlds();
        let made = host.world.place(FormId(HOST_CLONE), Some(FormId(0x200)), [1.0, 2.0, 3.0], [0.0; 3], 1).unwrap();
        assert!(world_values(&host.world, made, false).is_none(), "the host does not send it");
        // A host that did (an older one) still does not make it in the guest's world.
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let bevy_world = bevy::ecs::world::World::new();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let value = Value::Exists { base: HOST_CLONE, cell: 0x200, pos: [1.0, 2.0, 3.0], rot: [0.0; 3] };
        super::apply(&mut guest, &mut HashMap::new(), &Change { reference: made.0, value }, None, &mut commands, false);
        assert!(guest.world.peek(made).is_none(), "the guest makes none");
    }

    #[test]
    fn destruction_of_a_clone_stays_local_even_after_deletion_and_load() {
        let (mut host, _) = two_worlds();
        let id = host.world.place(FormId(HOST_CLONE), None, [0.0; 3], [0.0; 3], 1).unwrap();
        let door = FormId(0x133881);
        assert_eq!(shared_destroyed(&host.world, [id, door]), BTreeSet::from([door.0]));
        host.world.set_deleted(id, true).unwrap();
        let back = fnv_sim::World::restore(host.forms, host.refs, &host.world.snapshot()).unwrap();
        assert_eq!(shared_destroyed(&back, [id, door]), BTreeSet::from([door.0]));
    }

    #[test]
    fn clone_drops_stay_local_even_with_an_older_peer() {
        let (mut host, mut guest) = two_worlds();
        let mut item = guest.forms.bases[&FormId(0x433C)].clone();
        item.id = FormId(HOST_CLONE);
        guest.forms.upsert_runtime_base(item);
        guest.world.number_created_from(GUEST_CREATED);
        let local = guest.world.place(FormId(HOST_CLONE), None, [0.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(local).unwrap().player_drop = true;
        assert!(world_values(&guest.world, local, true).is_none());
        assert_eq!(decide_take(&mut guest, &mut checks::HostChecks::default(), true, local.0, Ok(())), Take::Unknown);
        assert!(own_drops(&guest.world, &BTreeSet::new(), &BTreeSet::new()).is_empty());
        let data = ItemData::default();
        assert!(host_make_drop(&mut host, HOST_CLONE, None, [0.0; 3], [0.0; 3], 1, &data).is_err());
        let id = FormId::FIRST_DYNAMIC;
        let mut r = Repl::default();
        assert!(!guest_made(&mut r, &mut guest, local, id, &mut Vec::new()));
        assert!(!guest.world.peek(local).unwrap().deleted());
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::new());
        let mut commands = Commands::new(&mut queue, &world);
        for value in [
            Value::Item { base: HOST_CLONE, count: 2, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data },
            Value::Enabled { enabled: true, deleted: false },
            Value::Place { cell: 0, pos: [1.0; 3], rot: [0.0; 3], scale: 0.0 },
        ] {
            assert!(!apply_heard(&mut guest, &mut r, &Change { reference: id.0, value }, None, &mut commands));
        }
        assert!(guest.world.peek(id).is_none());
    }

    #[test]
    fn replicated_changes_leave_a_materialised_guest_clone_alone() {
        let (mut host, mut guest) = two_worlds();
        let local = guest.world.place(FormId(HOST_CLONE), None, [1.0; 3], [0.0; 3], 1).unwrap();
        let remote = host.world.place(FormId(0x4300), None, [2.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(local, remote);
        host.world.set_deleted(remote, true).unwrap();
        send_to_guest(&host, &mut guest, &[remote]);

        let state = guest.world.peek(local).unwrap();
        assert_eq!(state.base, FormId(HOST_CLONE));
        assert!(!state.deleted());
        assert_eq!(state.pos, [1.0; 3]);
    }

    #[test]
    fn a_clone_look_does_not_supply_a_base_for_an_actor_spawn() {
        let (_, mut guest) = two_worlds();
        let mut r = Repl::default();
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::new());
        let mut commands = Commands::new(&mut queue, &world);
        let value = Value::Look { base: HOST_CLONE, level: 1, all_levels: false, rolls: 0, worn: vec![] };
        let c = Change { reference: FormId::FIRST_DYNAMIC.0, value };
        apply_heard(&mut guest, &mut r, &c, None, &mut commands);
        assert!(!r.slow.contains_key(&c.reference));
    }

    #[test]
    fn an_ordinary_host_placement_supersedes_a_pre_join_tombstone_only_on_success() {
        let (mut host, mut guest) = two_worlds();
        let id = guest.world.place(FormId(0x433C), None, [0.0; 3], [0.0; 3], 1).unwrap();
        guest.world.set_deleted(id, true).unwrap();
        guest.world = fnv_sim::World::restore(guest.forms, guest.refs, &guest.world.snapshot()).unwrap();
        guest.world.number_created_from(GUEST_CREATED);
        assert!(guest.world.place_as(id, FormId(0xBAD), None, [0.0; 3], [0.0; 3]).is_err());
        assert_eq!(guest.world.deleted_base(id), Some(FormId(0x433C)));
        let mine = host.world.place(FormId(0x4300), None, [1.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(mine, id);
        send_to_guest(&host, &mut guest, &[mine]);
        assert_eq!(guest.world.deleted_base(id), None);
        let saved = guest.world.snapshot();
        assert!(!saved.deleted_created.contains_key(&id));
        assert_eq!(saved.refs[&id].base, FormId(0x4300));
        assert_eq!(saved.next_dynamic, GUEST_CREATED);
    }

    fn retired_clone_save(seed: &fnv_game::Game, id: FormId, alias: FormId, original: FormId) -> fnv_game::game::GameSnapshot {
        use fnv_game::game::RetiredSceneBase;

        seed.data.upsert_runtime_form_meta(original, *b"MISC", None, None, None);
        let mut before = seed.checked_snapshot().unwrap();
        before.format = "fnv.game.state/2-retired-scenes".into();
        before.clone_sequence_floor = Some(alias.0 - fnv_extender::nvse_data::CLONE_LOCAL);
        before.sim.next_dynamic = id.0 + 1;
        before.sim.deleted_created.insert(id, alias);
        before.retired_scene_bases.insert(alias, RetiredSceneBase { original, kind: *b"MISC", model_override: None });
        before
    }

    #[test]
    fn a_clone_deleted_in_this_session_leaves_its_number_to_the_host() {
        let (mut host, mut guest) = two_worlds();
        let alias = FormId(HOST_CLONE);
        let id = guest.world.place(alias, None, [5.0; 3], [0.0; 3], 1).unwrap();
        let mine = host.world.place(FormId(0x4300), None, [1.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(mine, id);
        // Alive, it is this game's own: the host's reference stays out.
        send_to_guest(&host, &mut guest, &[mine]);
        assert_eq!(guest.world.peek(id).unwrap().base, alias);
        // Deleted, and no save or load since: the host's reference takes the number.
        guest.world.set_deleted(id, true).unwrap();
        send_to_guest(&host, &mut guest, &[mine]);
        let state = guest.world.peek(id).unwrap();
        assert_eq!((state.base, state.pos, state.deleted()), (FormId(0x4300), [1.0; 3], false));
        assert_eq!(guest.world.deleted_base(id), None);
    }

    #[test]
    fn an_ordinary_host_reference_over_a_retired_guest_clone_allows_a_save() {
        use fnv_game::game::GameSnapshot;

        let (mut host, mut sim) = two_worlds();
        let (alias, original, ordinary) = (FormId(HOST_CLONE), FormId(0x433C), FormId(0x4300));
        sim.forms.remove_runtime_base(alias);
        let id = host.world.place(ordinary, None, [2.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(id, FormId::FIRST_DYNAMIC);

        let (forms, refs) = (sim.forms, sim.refs);
        let seed = crate::outfits::tests::game(sim.world);
        let before = retired_clone_save(&seed, id, alias, original);
        let load = |snapshot: &GameSnapshot| {
            let world = fnv_sim::World::restore(forms, refs, &snapshot.sim).unwrap();
            fnv_extender::restore(seed.data, world, seed.cfg, snapshot).unwrap()
        };
        let mut guest = load(&before);
        assert_eq!(guest.world.deleted_base(id), Some(alias));
        guest.coop_guest = true;
        guest.world.number_created_from(GUEST_CREATED);
        sim.world = guest.world;
        send_to_guest(&host, &mut sim, &[id]);
        guest.world = sim.world;

        // Save validates the joined world before composing the guest's solo save.
        let live = guest.checked_snapshot().unwrap();
        assert_eq!(live.sim.refs[&id].base, ordinary);
        assert!(!live.sim.deleted_created.contains_key(&id));
        assert!(!live.retired_scene_bases.contains_key(&alias));

        let save = before.with_character_of(&live);
        let bytes = serde_json::to_vec(&save).unwrap();
        let restored = load(&serde_json::from_slice(&bytes).unwrap());
        assert!(restored.world.peek(id).is_none());
        assert_eq!(restored.world.deleted_base(id), Some(alias));
        assert_eq!(restored.checked_snapshot().unwrap().retired_scene_bases, save.retired_scene_bases);
    }

    #[test]
    fn a_joined_guest_can_quicksave_and_reload_over_the_hosts_scene_clone() {
        use fnv_game::game::GameSnapshot;
        use fnv_sim::world::TemporarySceneBase;

        let (mut host, _) = two_worlds();
        let (_, mut sim) = two_worlds();
        let (alias, original) = (FormId(HOST_CLONE), FormId(0x433C));
        let overlay = sim.forms.get(alias).unwrap().as_ref().clone();
        host.forms.remove_runtime_base(alias);
        sim.forms.remove_runtime_base(alias);
        let scene = TemporarySceneBase { original, model_override: None };
        let id = host.world.place_temporary_scene_base(alias, scene, None, [1.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(id, FormId(0xFF00_0000));
        let mine = host.world.place(FormId(0x4300), None, [2.0; 3], [0.0; 3], 1).unwrap();

        // Load the guest's pre-join save with the same retired reference and alias.
        let seed = crate::outfits::tests::game(sim.world);
        let before = retired_clone_save(&seed, id, alias, original);
        let (forms, refs) = (sim.forms, sim.refs);
        let load = |s: &GameSnapshot| {
            let world = fnv_sim::World::restore(forms, refs, &s.sim).unwrap();
            fnv_extender::restore(seed.data, world, seed.cfg, s).unwrap()
        };
        let mut guest = load(&before);
        guest.coop_guest = true;
        guest.world.number_created_from(GUEST_CREATED);
        // #9436: make the number resolvable during replication. On unfixed main
        // Exists then places the host's alias here and checked_snapshot refuses it
        // even after the overlay goes away. The ordinary mine must still arrive.
        sim.world = guest.world;
        sim.forms.upsert_runtime_base(overlay);
        send_to_guest(&host, &mut sim, &[id, mine]);
        sim.forms.remove_runtime_base(alias);
        guest.world = sim.world;
        let bytes = serde_json::to_vec(&guest.checked_snapshot().unwrap()).unwrap();
        let saved: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
        let back = load(&saved);
        assert_eq!(back.world.deleted_base(id), Some(alias));
        assert!(back.world.peek(id).is_none());
        assert_eq!(back.world.peek(mine).unwrap().base, FormId(0x4300));
        assert_eq!(back.checked_snapshot().unwrap().retired_scene_bases, before.retired_scene_bases);
    }

    fn launch(shooter: u32, projectile: u32) -> nvf_play::combat::Launch {
        nvf_play::combat::Launch { started: std::time::Instant::now(), projectile: FormId(projectile), weapon: FormId(0x77), shooter: FormId(shooter), at: [10.0, 20.0, 30.0], dir: [0.0, 1.0, 0.0] }
    }

    #[test]
    fn the_host_sends_a_flame_as_a_shot_and_not_faster_than_the_gap_or_a_guests_own() {
        let mut gate = ShotGate::default();
        let flame = launch(0x100, 0x55);
        let sampled = flame.started + std::time::Duration::from_millis(40);
        let sent = shots_for(&[flame], &[], &mut gate, 1.0, sampled);
        assert_eq!(sent, vec![Shot { projectile: 0x55, weapon: 0x77, shooter: 0x100, origin: [10.0, 20.0, 30.0], dir: [0.0, 1.0, 0.0], age_ms: 40 }]);
        // The same shooter's next flame a frame later is not sent; one a gap later is.
        assert!(shots_for(&[flame], &[], &mut gate, 1.0 + 1.0 / 60.0, sampled).is_empty());
        assert_eq!(shots_for(&[flame], &[], &mut gate, 1.0 + repl::SHOT_GAP + 0.01, sampled + std::time::Duration::from_secs(1))[0].age_ms, Shot::AGE_MAX_MS);
        // A guest's stand-in's shot goes nowhere: that guest has it already.
        assert!(shots_for(&[launch(0x200, 0x55)], &[0x200], &mut ShotGate::default(), 5.0, sampled).is_empty());
        // What went is what the guest unpacks.
        assert_eq!(repl::unpack_shot(&repl::pack_shot(&sent[0])), Some(sent[0]));
    }

    #[test]
    fn a_shot_goes_to_the_guests_in_the_hosts_place_and_in_sight() {
        let here = Place::Exterior(0xDA726);
        let s = Shot { projectile: 0x55, weapon: 0x77, shooter: 0x100, origin: [0.0; 3], dir: [1.0, 0.0, 0.0], age_ms: 0 };
        let guests: Vec<GuestAt> = vec![(0, here, [100.0, 0.0, 0.0], 0.0), (1, here, [BLAST_SIGHT * 2.0, 0.0, 0.0], 0.0), (2, Place::Interior(5), [0.0; 3], 0.0)];
        assert_eq!(shot_audience(&s, Some(here), &guests), vec![0]);
        assert!(shot_audience(&s, None, &guests).is_empty());
    }

    #[test]
    fn the_guest_starts_the_flight_late_by_the_age_it_was_told_and_no_more_than_the_cap() {
        let s = Shot { projectile: 0x55, weapon: 0x77, shooter: 0x100, origin: [1.0, 2.0, 3.0], dir: [0.0, 0.0, 1.0], age_ms: 100 };
        let r = shot_remote(&s);
        assert_eq!((r.projectile, r.weapon, r.shooter, r.origin, r.dir), (FormId(0x55), FormId(0x77), FormId(0x100), [1.0, 2.0, 3.0], [0.0, 0.0, 1.0]));
        assert!((r.lead - 0.1).abs() < 1e-6);
        assert!((shot_remote(&Shot { age_ms: 60_000, ..s }).lead - 0.25).abs() < 1e-6);
    }

    /// The ground impacts `blasts` from another game make here, over flat ground at height 0.
    fn received_ground_impacts(blasts: &[Blast]) -> Vec<nvf_play::combat::RemoteImpact> {
        use fnv_combat::fx::{ExplosionFx, FxForms, Impact as ImpactData};
        use nvf_play::{combat::RemoteImpact, phys::PhysState, sfx::Sfx};
        let mut forms = FxForms::default();
        let (set, ipct) = (FormId(0x710), FormId(0x711));
        forms.explosions.insert(FormId(0x700), ExplosionFx { impact_dataset: Some(set), ..Default::default() });
        forms.explosions.insert(FormId(0x701), ExplosionFx::default());
        forms.impact_sets.insert(set, [Some(ipct); 12]);
        forms.impacts.insert(ipct, ImpactData::default());
        let mut phys = PhysState::default();
        phys.world.add_terrain((0, 0), &vec![0.0; fnv_world::land::SIDE * fnv_world::land::SIDE]);
        phys.world.update_queries();
        let mut coop = Coop::new(String::new());
        coop.repl.blasts_in.extend_from_slice(blasts);
        let mut a = App::new();
        a.insert_resource(coop)
            .insert_resource(phys)
            .insert_resource(Sfx::new(forms))
            .add_message::<nvf_play::combat::ExplosionFx>()
            .add_message::<nvf_play::sfx::PlaySound>()
            .add_message::<RemoteImpact>()
            .add_systems(Update, blasts_in);
        a.update();
        let hits = a.world_mut().resource_mut::<Messages<RemoteImpact>>().drain().collect();
        a.update();
        assert!(a.world_mut().resource_mut::<Messages<RemoteImpact>>().drain().next().is_none());
        hits
    }

    /// A grenade another player threw goes off just above the ground: its data set's impact
    /// shows on the ground under it here too (#6477).
    #[test]
    fn another_players_blast_strikes_the_ground_under_it() {
        let hits = received_ground_impacts(&[Blast { explosion: 0x700, pos: [100.0, 200.0, 40.0], look: Blast::OWN }]);
        assert_eq!(hits.len(), 1);
        let h = hits[0];
        assert_eq!((h.impact, h.actor, h.no_spray, h.no_decal), (FormId(0x711), None, false, false));
        assert_eq!(&h.point[..2], &[100.0, 200.0]);
        assert!(h.point[2].abs() < 0.01 && h.normal[2] > 0.99);
    }

    /// None for a blast that throws up water, one without a data set, or one high up.
    #[test]
    fn a_blast_over_water_or_far_above_the_ground_strikes_none() {
        let b = Blast { explosion: 0x700, pos: [100.0, 200.0, 5.0], look: Blast::OWN };
        let hits = received_ground_impacts(&[
            Blast { look: Blast::HIDDEN, ..b },
            Blast { look: Blast::SURFACE, ..b },
            Blast { explosion: 0x701, ..b },
            Blast { pos: [100.0, 200.0, 300.0], ..b },
            Blast { pos: [300.0, 200.0, 5.0], ..b },
        ]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].point[0], 300.0);
    }

    #[test]
    fn a_blast_goes_to_the_guests_in_its_place_and_in_sight_not_back_to_its_sender() {
        let b = Blast { explosion: 0x0001_540D, pos: [0.0, 0.0, 0.0], look: Blast::OWN };
        let here = Place::Exterior(0xDA726);
        let guests: Vec<GuestAt> = vec![
            (0, here, [100.0, 0.0, 0.0], 0.0),
            (1, here, [REACH + 1.0, 0.0, 0.0], 0.0),
            (2, Place::Interior(0x1555FD), [100.0, 0.0, 0.0], 0.0),
            (3, here, [0.0, -2000.0, 0.0], 0.0),
        ];
        assert_eq!(blast_audience(&b, None, Some(here), &guests), vec![0, 3], "the host's: in place and in sight");
        assert_eq!(blast_audience(&b, Some(0), Some(here), &guests), vec![3], "a guest's: not itself");
        assert!(blast_audience(&b, None, None, &guests).is_empty(), "no place known: nobody");
    }

    #[test]
    fn an_impact_goes_to_the_guests_in_its_place_and_in_sight_not_back_to_its_sender() {
        let here = Place::Exterior(0xDA726);
        let guests: Vec<GuestAt> = vec![(0, here, [100.0, 0.0, 0.0], 0.0), (1, here, [REACH + 1.0, 0.0, 0.0], 0.0), (2, Place::Interior(0x1555FD), [100.0, 0.0, 0.0], 0.0), (3, here, [0.0, -2000.0, 0.0], 0.0)];
        assert_eq!(impact_audience([0.0; 3], None, Some(here), &guests), vec![0, 3], "the host's: in place and in sight");
        assert_eq!(impact_audience([0.0; 3], Some(0), Some(here), &guests), vec![3], "a guest's: not itself");
        assert!(impact_audience([0.0; 3], None, None, &guests).is_empty(), "no place known: nobody");
    }

    #[test]
    fn an_impact_goes_on_the_wire_only_as_one_the_wire_takes() {
        use nvf_play::combat::ImpactFx;
        let fx = ImpactFx { impact: FormId(0x1234), shooter: FormId::PLAYER_REF, point: [1.0, 2.0, 3.0], normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: Some(0x10_2030), no_spray: true, no_decal: false, splatter: false, shot: None };
        let i = wire_impact(fx).unwrap();
        assert_eq!((i.ipct, i.actor, i.flags), (0x1234, 0x10_2030, Impact::NO_SPRAY));
        assert_eq!(wire_impact(ImpactFx { actor: None, no_decal: true, ..fx }).map(|i| (i.actor, i.flags)), Some((0, Impact::NO_SPRAY | Impact::NO_DECAL)));
        assert!(wire_impact(ImpactFx { normal: [0.0; 3], ..fx }).is_none(), "no normal");
        assert!(wire_impact(ImpactFx { point: [f32::NAN, 0.0, 0.0], ..fx }).is_none(), "not finite");
    }

    #[test]
    fn a_guests_meltdown_follows_the_guests_place_and_reaches_the_guest_itself() {
        let b = Blast { explosion: 0x0001_540D, pos: [0.0, 0.0, 0.0], look: Blast::OWN };
        let (hosts, elsewhere) = (Place::Exterior(0xDA726), Place::Interior(0x1555FD));
        let guests: Vec<GuestAt> = vec![
            (0, elsewhere, [100.0, 0.0, 0.0], 0.0), // the killer, away from the host
            (1, hosts, [100.0, 0.0, 0.0], 0.0),     // in the host's cell: not in sight of the kill
            (2, elsewhere, [200.0, 0.0, 0.0], 0.0), // with the killer
        ];
        let at = blast_place(None, Some(0), Some(hosts), &guests);
        assert_eq!(at, Some(elsewhere), "the guest's place, not the host's");
        assert_eq!(blast_audience(&b, None, at, &guests), vec![0, 2], "the killer gets it from the host, and the guest beside it; not the one in the host's cell");
        assert_eq!(blast_place(None, None, Some(hosts), &guests), Some(hosts), "the host's own: the host's place");
        assert_eq!(blast_place(Some(2), None, Some(hosts), &guests), Some(elsewhere), "a guest's own: its place");
        assert_eq!(blast_place(None, Some(9), Some(hosts), &guests), None, "a guest gone: nobody");
    }

    #[test]
    fn an_impact_goes_on_once_where_no_other_game_draws_it() {
        let npc = 0x0010_0A01;
        let stand_in = 0xFF00_0801;
        let theirs = [stand_in];
        assert!(impact_goes(true, FormId::PLAYER_REF.0, false, &theirs) && impact_goes(true, npc, false, &theirs), "the host sends its player's and its NPCs' bullets'");
        assert!(!impact_goes(true, npc, true, &theirs), "...not where a flame, beam or missile it sends whole landed: the guests draw that landing");
        assert!(!impact_goes(true, FormId::PLAYER_REF.0, true, &theirs), "its player's flight neither");
        assert!(!impact_goes(true, stand_in, false, &theirs), "...nor a guest's stand-in's: that guest showed its own and sends it");
        assert!(impact_goes(false, FormId::PLAYER_REF.0, false, &[]) && impact_goes(false, FormId::PLAYER_REF.0, true, &[]), "a guest sends its own player's, a flight's too (the host sends no stand-in's shot)");
        assert!(!impact_goes(false, npc, false, &[]), "...and not another actor's");
    }

    #[test]
    fn a_blast_goes_on_when_a_shot_of_its_own_game_caused_it() {
        assert!(blast_goes(true, false, false, true, true) && blast_goes(true, false, false, true, false), "the host sends its player's and its NPCs'");
        assert!(blast_goes(false, false, false, true, true), "a guest sends its own player's, its water splash too (it carries its blast's own)");
        assert!(!blast_goes(false, false, false, true, false), "...and not another actor's");
        assert!(!blast_goes(true, false, false, false, true), "a destructible's or a mine's stays in its game");
        assert!(blast_goes(true, false, false, true, false), "the host's scripted blast has no cause (own is false) and goes");
        assert!(!blast_goes(false, false, false, true, false), "a guest sends no blast of a cause that is not its player's");
        assert!(!blast_goes(true, true, false, true, true), "gore goes as its part does");
        assert!(!blast_goes(true, false, true, true, true), "one shown for another game goes no further");
    }

    #[test]
    fn every_look_goes_the_waters_splash_too() {
        use nvf_play::combat::ExplosionLook;
        assert_eq!(wire_look(ExplosionLook::WaterSurface), Blast::SURFACE);
        assert_eq!(wire_look(ExplosionLook::Hidden), Blast::HIDDEN);
        assert_eq!(wire_look(ExplosionLook::Own), Blast::OWN);
    }

    const WORLD_CELL: u32 = 0x0010_C000;
    const PLATE: u32 = 0x0010_0010;
    const SHELF_BOX: u32 = 0x0010_0011;
    const CRATE_REF: u32 = 0x0010_0012;

    fn shared_world() -> nvf_play::sim::SimState {
        let mut forms = fnv_sim::forms::FormStore::default();
        let item = fnv_sim::forms::BaseData::Item(fnv_sim::forms::Item { kind: fnv_sim::forms::ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None });
        for (id, sig, data) in [(0x30u32, *b"MISC", item), (0x31, *b"ACTI", fnv_sim::forms::BaseData::Activator)] {
            forms.bases.insert(FormId(id), fnv_sim::forms::BaseForm { id: FormId(id), sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(FormId(id), sig);
        }
        let mut refs = fnv_sim::RefTable::default();
        for (id, base, x) in [(PLATE, 0x30, 100.0), (SHELF_BOX, 0x30, 120.0), (CRATE_REF, 0x31, 100.0)] {
            refs.refs.insert(
                FormId(id),
                fnv_sim::refs::PlacedRef {
                    id: FormId(id), sig: *b"REFR", edid: None, base: FormId(base), cell: Some(FormId(WORLD_CELL)), stored_in: None, plugin: 0, flags: 0,
                    in_persistent_group: false, pos: [x, 0.0, 0.0], rot: [0.0; 3], scale: None, count: None, ammo: None,
                    health: None, owner: None, lock: None, teleport: None, enable_parent: None, linked: None,
                    patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
                    open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
                    prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
                },
            );
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(refs)));
        nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    /// What the host sends of an item a player took, as the guest's game applies it.
    fn taken_there(host: &mut nvf_play::sim::SimState, guest: &mut nvf_play::sim::SimState, reference: u32, shared_items: bool) -> bool {
        let values = world_values(&host.world, FormId(reference), shared_items).unwrap();
        let mut bevy_world = bevy::ecs::world::World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for value in values {
            super::apply(guest, &mut slow, &Change { reference, value }, None, &mut commands, shared_items);
        }
        queue.apply(&mut bevy_world);
        guest.world.peek(FormId(reference)).is_some_and(|s| s.deleted())
    }

    /// Items lying in the world, shared loot on: what one player took is gone for every other
    /// player; off, it stays for them (per-player loot); a thing that is no item is not affected.
    #[test]
    fn an_item_of_the_world_one_player_took_is_gone_for_everyone_only_with_shared_loot() {
        for shared in [false, true] {
            let (mut host, mut guest) = (shared_world(), shared_world());
            host.world.set_deleted(FormId(PLATE), true).unwrap();
            assert_eq!(taken_there(&mut host, &mut guest, PLATE, shared), shared, "shared loot {shared}: gone for the other player");
            // The other item is untouched on both.
            assert!(!guest.world.peek(FormId(SHELF_BOX)).is_some_and(|s| s.deleted()));
        }
        // The guest's pickup first (the host decided it: deleted there too) reaches the guest's own
        // other copy the same way, and a host's disable of a thing that is no item goes either way.
        for shared in [false, true] {
            let (mut host, mut guest) = (shared_world(), shared_world());
            host.world.set_deleted(FormId(CRATE_REF), true).unwrap();
            assert!(taken_there(&mut host, &mut guest, CRATE_REF, shared), "a thing that is no item: the host's word as before");
        }
    }

    /// With shared loot on, the host's `deleted` flag is authoritative in both directions:
    /// when a guest's pickup is refused (e.g. out of reach) after the guest locally deleted the
    /// world item, the host's `deleted: false` restores the guest's world copy so the item is
    /// not lost; with shared loot off, a guest's local deletion stays its own.
    #[test]
    fn a_refused_world_pickup_restores_the_hosts_authoritative_world_item() {
        let (mut host, mut guest) = (shared_world(), shared_world());
        let mut hc = checks::HostChecks::default();
        // Guest picks up PLATE locally (deleting its world copy), but is out of reach on the host.
        guest.world.set_deleted(FormId(PLATE), true).unwrap();
        let far = checks::Guest { feet: [4000.0, 0.0, 0.0], ..near() };
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&far), None, PLATE), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: Some(checks::why::TAKE_REACH) });
        assert!(!host.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()), "host kept the world item");
        // Digest sees the divergence under shared loot so the host's authoritative world state
        // restores the guest's world copy (complementing Loose::Refused dropping held units).
        let host_d = digest_of_ref(FormId(PLATE), &world_values(&host.world, FormId(PLATE), true).unwrap());
        let guest_d = digest_of_ref(FormId(PLATE), &world_values(&guest.world, FormId(PLATE), true).unwrap());
        assert_ne!(host_d, guest_d, "shared loot digest detects deleted mismatch");
        assert!(!taken_there(&mut host, &mut guest, PLATE, true), "refused pickup restores the world item on the guest");
        // Control: with shared loot off, per-player loot keeps the guest's local deletion and digests agree.
        guest.world.set_deleted(FormId(PLATE), true).unwrap();
        let host_off = digest_of_ref(FormId(PLATE), &world_values(&host.world, FormId(PLATE), false).unwrap());
        let guest_off = digest_of_ref(FormId(PLATE), &world_values(&guest.world, FormId(PLATE), false).unwrap());
        assert_eq!(host_off, guest_off, "per-player loot ignores deleted in digest");
        assert!(taken_there(&mut host, &mut guest, PLATE, false), "shared loot off keeps per-player deletion");
    }

    fn near() -> checks::Guest {
        checks::Guest { space: WORLD_CELL, feet: [0.0; 3] }
    }

    fn take_world(host: &mut nvf_play::sim::SimState, hc: &mut checks::HostChecks, shared_items: bool, guest: Option<&checks::Guest>, phys: Option<&nvf_play::phys::PhysState>, reference: u32) -> Take {
        let reach = match guest {
            Some(g) => checks::took(&checks::SimWorld { sim: host, combat: None, phys }, g, reference, shared_items),
            None => Err(checks::why::TAKE_TARGET),
        };
        decide_take(host, hc, shared_items, reference, reach)
    }

    /// The host's decision on a guest's pickup of an item of the world.
    #[test]
    fn the_host_decides_a_guests_pickup_of_a_world_item_first_come_first_served() {
        let mut host = shared_world();
        let mut hc = checks::HostChecks::default();
        // Off: an item of the world is the guest's own business.
        assert_eq!(take_world(&mut host, &mut hc, false, Some(&near()), None, PLATE), Take::Unknown);
        assert!(!host.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        // On: the first pickup is taken for everyone (host deletes it), the second finds it gone.
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&near()), None, PLATE), Take::Grant { count: 1 });
        assert!(host.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&near()), None, PLATE), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: None }, "already taken: given back");
        // Out of reach, or in another space: given back, and the item stays.
        let far = checks::Guest { feet: [4000.0, 0.0, 0.0], ..near() };
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&far), None, SHELF_BOX), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: Some(checks::why::TAKE_REACH) });
        let elsewhere = checks::Guest { space: WORLD_CELL + 1, ..near() };
        assert!(matches!(take_world(&mut host, &mut hc, true, Some(&elsewhere), None, SHELF_BOX), Take::Refuse { why: Some(_), .. }));
        // Not an item, nor a guest the host knows.
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&near()), None, CRATE_REF), Take::Unknown);
        assert_eq!(take_world(&mut host, &mut hc, true, None, None, SHELF_BOX), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: Some(checks::why::TAKE_TARGET) });
        // A player's drop is the guests' own as before, shared loot or not.
        host.world.get(FormId(SHELF_BOX)).unwrap().player_drop = true;
        assert_eq!(take_world(&mut host, &mut hc, false, Some(&near()), None, SHELF_BOX), Take::Grant { count: 1 });
    }

    const GUN: u32 = 0x0001_4EA9;
    const GUN_MOD: u32 = 0x0001_4EAA;
    const PLAYER_BASE: u32 = 0x7;

    /// A world that knows one weapon, with a first mod slot (and no other), and the player.
    fn gun_world() -> nvf_play::sim::SimState {
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Item, ItemKind, WeaponTraits};
        let item = |kind, traits| {
            BaseData::Item(Item { kind, value: Some(100), money: None, auto_worth: None, weight: Some(3.0), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: traits })
        };
        let mut forms = fnv_sim::forms::FormStore::default();
        let traits = WeaponTraits { mods: [Some(FormId(GUN_MOD)), None, None], ..Default::default() };
        for (id, sig, data) in [(GUN, *b"WEAP", item(ItemKind::Weapon, Some(traits))), (GUN_MOD, *b"IMOD", item(ItemKind::Misc, None)), (PLAYER_BASE, *b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }))] {
            let id = FormId(id);
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(id, sig);
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    /// A weapon at 41 % with its mod, put away with 7 rounds, owned.
    fn worn_gun() -> fnv_sim::inventory::Extra {
        fnv_sim::inventory::Extra { condition: Some(0.41), mods: 1, magazine: Some(7), owner: Some(FormId(0x13BA3)), ..Default::default() }
    }

    #[test]
    fn what_a_drop_carries_goes_over_the_wire_and_back_whole() {
        for e in [worn_gun(), fnv_sim::inventory::Extra::default(), fnv_sim::inventory::Extra { condition: Some(0.0), ..Default::default() }, fnv_sim::inventory::Extra { mods: 5, ..Default::default() }] {
            assert_eq!(extra_of(&data_of(&e)), e, "{e:?}");
        }
        // A worn or planted state is not a drop's.
        let e = fnv_sim::inventory::Extra { equipped: true, live: true, ..worn_gun() };
        assert_eq!(extra_of(&data_of(&e)), worn_gun());
        // A condition of 1 is whole, kept as none as the inventory keeps it; a wild one
        // from the wire is held to 0 and 1.
        assert_eq!(extra_of(&ItemData { condition: Some(1.0), ..Default::default() }).condition, None);
        assert_eq!(extra_of(&ItemData { condition: Some(9.0), mods: 0xFF, magazine: Some(u16::MAX), owner: None }), fnv_sim::inventory::Extra { mods: 7, magazine: Some(u32::from(ItemData::MAGAZINE_MAX)), ..Default::default() });
    }

    /// A guest drops a damaged, modded weapon; the host makes it; another player's game
    /// has it from the host's change and picks it up: the item arrives as it was dropped.
    #[test]
    fn a_damaged_weapon_one_player_drops_is_picked_up_damaged_by_another() {
        use bevy::ecs::world::CommandQueue;
        let mut host = gun_world();
        // The host makes what the guest dropped (as `host_loose` does).
        let made = host.world.place(FormId(GUN), None, [10.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
        {
            let s = host.world.get(made).unwrap();
            s.player_drop = true;
            s.extra = extra_of(&data_of(&worn_gun()));
        }
        // What the host tells the other players, over the wire.
        let values = world_values(&host.world, made, false).unwrap();
        let item = values.iter().find(|v| matches!(v, Value::Item { .. })).expect("a player's drop is shared");
        let Value::Item { data, .. } = item else { unreachable!() };
        assert_eq!(*data, data_of(&worn_gun()), "the host's copy carries its data");
        let wire = repl::pack_changes(&[Change { reference: made.0, value: item.clone() }], 1100).remove(0);
        let heard = repl::unpack_changes(&wire).expect("it parses");
        // The other player's game makes its copy from it.
        let mut guest = gun_world();
        let mut slow = HashMap::new();
        let mut bevy_world = bevy::ecs::world::World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(super::apply(&mut guest, &mut slow, &heard[0], None, &mut commands, false), "the copy is made");
        assert_eq!(guest.world.peek(made).map(|s| s.extra), Some(extra_of(&data_of(&worn_gun()))), "its copy has the drop's condition and mods");
        // It picks it up, as in single player (`World::activate`): the unit is as dropped.
        guest.world.activate(FormId::PLAYER_REF, made).expect("picked up");
        let got: Vec<_> = guest.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().groups().collect();
        assert_eq!(got, vec![(FormId(GUN), worn_gun(), 1)], "a damaged weapon with its mod, not a new one");
        let _ = &mut bevy_world;
    }

    /// The drop another player took first is given back from the inventory: the unit its
    /// pickup put in, not a sound one of the same weapon.
    #[test]
    fn a_refused_pickup_gives_back_the_damaged_weapon_not_a_sound_one() {
        let mut g = gun_world();
        let sound = fnv_sim::inventory::Extra::default();
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, sound).unwrap();
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, worn_gun()).unwrap();
        let back = give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun()));
        assert_eq!(back, 1);
        let left: Vec<_> = g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().groups().collect();
        assert_eq!(left, vec![(FormId(GUN), sound, 1)], "the sound one stays");
        // Nothing of those units left: nothing taken.
        assert_eq!(give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun())), 0);
        assert_eq!(g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().count(FormId(GUN)), 1);
    }

    /// A pistol fired twice and dropped from the menu carries its loaded rounds (they live in
    /// the combat cycle while it is in hand): through the drop, the wire and the host's copy.
    #[test]
    fn a_dropped_weapon_in_hand_keeps_its_loaded_rounds_to_the_other_player() {
        let e = Extra { equipped: true, ..worn_gun() };
        let (mut host, mut a) = (carrying(&[]), carrying(&[(e, 1)]));
        assert_eq!(nvf_play::combat::stash_magazine(&mut a.world, FormId(GUN), 10), Some(e.magazine), "on the equipped unit");
        let at = fnv_sim::inventory::Pick::row(Some(e.condition_or_whole()), e.mods);
        let made = a.world.player_drop_item_at(FormId(GUN), 1, at).expect("dropped")[0];
        assert_eq!(a.world.peek(made).and_then(|s| s.extra.magazine), Some(10), "the dropped item has the rounds");
        let on_host = guest_drop_to_host(&a, &mut host, made);
        assert_eq!(host.world.peek(on_host).and_then(|s| s.extra.magazine), Some(10), "and so does the host's copy");
        // Not dropped: the stash comes off the unit still in hand (None stays None).
        let plain_eq = Extra { equipped: true, magazine: None, ..worn_gun() };
        let mut b = carrying(&[(plain_eq, 1)]);
        let prev = nvf_play::combat::stash_magazine(&mut b.world, FormId(GUN), 10).expect("equipped");
        assert_eq!(prev, None);
        nvf_play::combat::unstash_magazine(&mut b.world, FormId(GUN), prev);
        assert_eq!(b.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().equipped_magazine(FormId(GUN)), None);
        // A pre-existing saved magazine on the equipped unit is restored rather than cleared.
        let mut c = carrying(&[(e, 1)]);
        let prev = nvf_play::combat::stash_magazine(&mut c.world, FormId(GUN), 10).expect("equipped");
        assert_eq!(prev, Some(7));
        nvf_play::combat::unstash_magazine(&mut c.world, FormId(GUN), prev);
        assert_eq!(c.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().equipped_magazine(FormId(GUN)), Some(7));
    }

    /// The link goes with a pickup held: its units go back in the inventory.
    #[test]
    fn pickups_held_when_the_link_goes_go_back_in_the_inventory() {
        let e = worn_gun();
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let held = guest_grabs(&mut guest, made);
        let mut r = Repl::default();
        r.held.insert(made.0, held);
        assert_eq!(return_held(&mut guest, &mut r), 1);
        assert!(r.held.is_empty());
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "the very unit, back in");
    }

    /// A pickup in the frame the host's word that it took the item arrives is the guest's own
    /// as well: the pickup is asked of the host, not taken as the host's alone.
    #[test]
    fn the_hosts_word_after_this_players_own_pickup_is_not_the_hosts_alone() {
        let e = worn_gun();
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let word = repl::Change { reference: made.0, value: Value::Enabled { enabled: false, deleted: true } };
        assert!(!took_here_first(&guest, &word), "the item still lies here: the host took it");
        pick_up(&mut guest, made);
        assert!(took_here_first(&guest, &word), "this player had it already");
    }

    /// A refusal that names units takes exactly those from the inventory, not another unit of
    /// the same condition and mods with another owner or magazine.
    #[test]
    fn a_late_refusal_takes_exactly_the_units_it_names() {
        let mut g = gun_world();
        let other = fnv_sim::inventory::Extra { owner: None, magazine: Some(2), ..worn_gun() };
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, other).unwrap();
        assert_eq!(give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun())), 0, "none of the named units: nothing goes");
        assert_eq!(gun_groups(&g), vec![(other, 1)]);
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, worn_gun()).unwrap();
        assert_eq!(give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun())), 1);
        assert_eq!(gun_groups(&g), vec![(other, 1)]);
    }

    /// A value that differs only in what the drop carries is another value: a digest finds
    /// a copy at the wrong condition.
    #[test]
    fn a_copy_at_the_wrong_condition_is_not_the_hosts() {
        let mut host = gun_world();
        let made = host.world.place(FormId(GUN), None, [0.0; 3], [0.0; 3], 1).unwrap();
        host.world.get(made).unwrap().player_drop = true;
        let whole = world_values(&host.world, made, false).unwrap();
        host.world.get(made).unwrap().extra = extra_of(&data_of(&worn_gun()));
        let worn = world_values(&host.world, made, false).unwrap();
        assert_ne!(repl::digest_of(&whole), repl::digest_of(&worn));
    }

    // ---- Items between players: the paths a drop and a pickup take, end to end ----

    type Extra = fnv_sim::inventory::Extra;

    /// A world whose player carries `stacks` of the gun.
    fn carrying(stacks: &[(Extra, i32)]) -> nvf_play::sim::SimState {
        let mut w = gun_world();
        for (e, n) in stacks {
            w.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), *n, *e).unwrap();
        }
        w
    }

    /// What the player carries of the gun: (extra, count), the groups in order.
    fn gun_groups(w: &nvf_play::sim::SimState) -> Vec<(Extra, i32)> {
        w.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or_else(Vec::new, |i| i.groups().filter(|g| g.0 == FormId(GUN)).map(|g| (g.1, g.2)).collect())
    }

    /// The player drops `n` of the gun's row `row` by hand (the inventory menu's drop, as
    /// in single player); the dropped reference.
    fn drop_by_hand(w: &mut nvf_play::sim::SimState, n: i32, row: &Extra) -> FormId {
        let at = fnv_sim::inventory::Pick::row(Some(row.condition_or_whole()), row.mods);
        let made = w.world.player_drop_item_at(FormId(GUN), n, at).expect("dropped");
        assert_eq!(made.len(), 1, "one entry of the stack");
        made[0]
    }

    /// A guest's drop reaches the host: over the wire as `Loose::Dropped`, made by the host
    /// as `host_loose` does ([`host_make_drop`]).
    fn guest_drop_to_host(guest: &nvf_play::sim::SimState, host: &mut nvf_play::sim::SimState, dropped: FormId) -> FormId {
        let s = guest.world.peek(dropped).unwrap().clone();
        assert!(s.player_drop);
        let sent = Loose::Dropped { local: dropped.0, base: s.base.0, count: s.count, cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot, data: data_of(&s.extra) };
        let Some(Loose::Dropped { base, cell, pos, rot, count, data, .. }) = repl::unpack_loose(&repl::pack_loose(&sent)) else { panic!("parses") };
        host_make_drop(host, base, (cell != 0).then_some(FormId(cell)), pos, rot, count, &data).unwrap()
    }

    /// What the host tells another player about the player's drop `made` (the host's
    /// change), as that player's game makes its copy.
    fn host_shows_to(host: &nvf_play::sim::SimState, made: FormId, other: &mut nvf_play::sim::SimState) {
        use bevy::ecs::world::CommandQueue;
        let values = world_values(&host.world, made, false).unwrap();
        let item = values.into_iter().find(|v| matches!(v, Value::Item { .. })).expect("a player's drop is shared");
        let wire = repl::pack_changes(&[Change { reference: made.0, value: item }], 1100).remove(0);
        let heard = repl::unpack_changes(&wire).unwrap();
        let (mut slow, bevy_world, mut queue) = (HashMap::new(), bevy::ecs::world::World::new(), CommandQueue::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(super::apply(other, &mut slow, &heard[0], None, &mut commands, false));
    }

    /// The player picks `made` up, as in single player.
    fn pick_up(w: &mut nvf_play::sim::SimState, made: FormId) {
        w.world.activate(FormId::PLAYER_REF, made).expect("picked up");
    }

    fn damaged(c: f32) -> Extra {
        Extra { condition: Some(c), ..Default::default() }
    }

    /// What single player does with the same drop: the unit dropped and picked up again in
    /// one game. The oracle for what co-op must hand over.
    fn single_player_unit(e: Extra) -> Extra {
        let mut w = carrying(&[(e, 1)]);
        let d = drop_by_hand(&mut w, 1, &e);
        pick_up(&mut w, d);
        let g = gun_groups(&w);
        assert_eq!(g.len(), 1);
        g[0].0
    }

    /// The drop goes by each route (host to guest, guest to host, guest to guest through
    /// the host); the unit that ends up picked up is single player's own.
    fn each_route_hands_over_the_unit(e: Extra) {
        let sp = single_player_unit(e);
        // Host drops; a guest picks it up.
        let (mut host, mut guest) = (carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut host, 1, &e);
        host_shows_to(&host, d, &mut guest);
        pick_up(&mut guest, d);
        assert_eq!(gun_groups(&guest), vec![(sp, 1)], "host to guest: {e:?}");
        // A guest drops; the host picks it up.
        let (mut host, mut guest) = (carrying(&[]), carrying(&[(e, 1)]));
        let d = drop_by_hand(&mut guest, 1, &e);
        let made = guest_drop_to_host(&guest, &mut host, d);
        pick_up(&mut host, made);
        assert_eq!(gun_groups(&host), vec![(sp, 1)], "guest to host: {e:?}");
        // A guest drops; another guest picks it up, from the host's copy.
        let (mut host, mut a, mut b) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut b);
        pick_up(&mut b, made);
        assert_eq!(gun_groups(&b), vec![(sp, 1)], "guest to guest: {e:?}");
        assert!(gun_groups(&a).is_empty(), "the dropper no longer has it");
    }

    #[test]
    fn condition_survives_a_drop_and_pickup_between_any_two_players() {
        each_route_hands_over_the_unit(damaged(0.41));
        each_route_hands_over_the_unit(damaged(0.0));
    }

    #[test]
    fn ownership_survives_and_an_owned_item_is_taken_as_in_single_player() {
        // Owned by someone else (a stolen or shop item), and owned and damaged.
        let owned = Extra { owner: Some(FormId(0x13BA3)), ..Default::default() };
        each_route_hands_over_the_unit(owned);
        each_route_hands_over_the_unit(Extra { condition: Some(0.5), ..owned });
        assert_eq!(single_player_unit(owned).owner, Some(FormId(0x13BA3)), "single player keeps the owner on the unit");
    }

    #[test]
    fn weapon_mods_survive_a_drop_and_pickup() {
        each_route_hands_over_the_unit(Extra { mods: 1, ..Default::default() });
        each_route_hands_over_the_unit(Extra { mods: 1, condition: Some(0.37), ..Default::default() });
    }

    #[test]
    fn a_magazine_survives_and_an_empty_one_stays_empty() {
        let loaded = Extra { magazine: Some(7), ..Default::default() };
        let empty = Extra { magazine: Some(0), ..Default::default() };
        each_route_hands_over_the_unit(loaded);
        each_route_hands_over_the_unit(empty);
        for e in [empty, Extra { magazine: Some(0), condition: Some(0.3), mods: 1, ..Default::default() }] {
            let d = data_of(&e);
            assert_eq!(d.magazine, Some(0), "0 is a magazine, not no data");
            assert_eq!(extra_of(&d).magazine, Some(0));
            // On the wire it is a byte pair more than no magazine, and it is not read as none.
            let mut with = Vec::new();
            d.write(&mut with);
            let mut without = Vec::new();
            ItemData { magazine: None, ..d }.write(&mut without);
            assert_eq!(with.len(), without.len() + 2);
            assert_eq!(ItemData::read(&mut repl::Reader(&with)), Some(d));
            assert_eq!(ItemData::read(&mut repl::Reader(&without)).map(|x| x.magazine), Some(None));
        }
        assert_ne!(data_of(&empty), data_of(&Extra::default()), "an empty magazine is not a plain item");
        // A drop at the host keeps it: as the host's copy, and again to another player.
        let (mut host, mut a, mut b) = (carrying(&[]), carrying(&[(empty, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &empty);
        let made = guest_drop_to_host(&a, &mut host, d);
        assert_eq!(host.world.peek(made).map(|s| s.extra.magazine), Some(Some(0)));
        host_shows_to(&host, made, &mut b);
        assert_eq!(b.world.peek(made).map(|s| s.extra.magazine), Some(Some(0)));
        // And a guest's pickup held out of the inventory and given back keeps it.
        pick_up(&mut b, made);
        let held = hold_pickup(&mut b, FormId(GUN), &empty, 1, 0.0).expect("held");
        assert!(gun_groups(&b).is_empty());
        assert_eq!(settle_pickup(&mut b, held, true), 1);
        assert_eq!(gun_groups(&b), vec![(empty, 1)]);
    }

    #[test]
    fn a_partial_stack_moves_exactly_its_count_and_units_are_not_smeared() {
        // 5 sound, 3 at 40 %, 2 at 40 % with a mod: the player drops 2 of the 40 % ones.
        let (sound, worn, modded) = (Extra::default(), damaged(0.4), Extra { mods: 1, ..damaged(0.4) });
        let (mut host, mut a, mut b) = (carrying(&[]), carrying(&[(sound, 5), (worn, 3), (modded, 2)]), carrying(&[(sound, 1)]));
        let d = drop_by_hand(&mut a, 2, &worn);
        assert_eq!(a.world.peek(d).map(|s| s.count), Some(2));
        let made = guest_drop_to_host(&a, &mut host, d);
        assert_eq!(host.world.peek(made).map(|s| (s.count, s.extra)), Some((2, worn)), "two, at their condition");
        host_shows_to(&host, made, &mut b);
        pick_up(&mut b, made);
        // The other player: its sound one apart from the two it picked up.
        assert_eq!(gun_groups(&b), vec![(sound, 1), (worn, 2)], "exactly 2 at 40 %, the sound unit unchanged");
        // The dropper: 1 of its 40 % left, the others untouched.
        assert_eq!(gun_groups(&a), vec![(sound, 5), (worn, 1), (modded, 2)]);
        // A stack dropped in two parts is two drops of the right sizes.
        let d2 = drop_by_hand(&mut a, 1, &worn);
        assert_eq!(a.world.peek(d2).map(|s| s.count), Some(1));
        assert_eq!(gun_groups(&a), vec![(sound, 5), (modded, 2)]);
    }

    /// A guest's pickup of the player's drop `made`, seen from the guest: its game puts the
    /// unit in the inventory, and it is held out until the host answers.
    fn guest_grabs(guest: &mut nvf_play::sim::SimState, made: FormId) -> Held {
        let (base, extra, count) = guest.world.peek(made).map(|s| (s.base, s.extra, s.count)).unwrap();
        pick_up(guest, made);
        assert_eq!(guest.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(base)), count, "the game's pickup put it in");
        let held = hold_pickup(guest, base, &extra, count, 0.0).expect("held");
        assert!(gun_groups(guest).is_empty(), "out of the inventory until the host says so");
        held
    }

    fn answer(host: &mut nvf_play::sim::SimState, hc: &mut checks::HostChecks, reference: FormId, reach: checks::Verdict) -> Take {
        decide_take(host, hc, false, reference.0, reach)
    }

    #[test]
    fn a_guests_pickup_goes_in_only_when_the_host_confirms() {
        let e = Extra { condition: Some(0.41), mods: 1, magazine: Some(0), owner: Some(FormId(0x13BA3)), ..Default::default() };
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let mut hc = checks::HostChecks::default();
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let held = guest_grabs(&mut guest, made);
        assert_eq!(held.count, 1);
        // The host answers the request: granted, once, and the item is gone from its world.
        assert_eq!(answer(&mut host, &mut hc, made, Ok(())), Take::Grant { count: 1 });
        assert!(host.world.peek(made).is_some_and(|s| s.deleted()));
        assert_eq!(settle_pickup(&mut guest, held, true), 1);
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "now it is in the inventory, as it was dropped");
    }

    #[test]
    fn a_refused_pickup_gives_the_guest_nothing_and_nothing_doubles() {
        let e = damaged(0.41);
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[(damaged(0.41), 1)]));
        let mut hc = checks::HostChecks::default();
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        // The guest already carries a unit of the same row: only the picked-up one is held.
        let held = {
            let (base, extra, count) = guest.world.peek(made).map(|s| (s.base, s.extra, s.count)).unwrap();
            pick_up(&mut guest, made);
            assert_eq!(gun_groups(&guest), vec![(e, 2)]);
            hold_pickup(&mut guest, base, &extra, count, 0.0).unwrap()
        };
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "its own unit stays");
        // Out of reach, or taken first: refused; the guest's held unit is dropped.
        let far = answer(&mut host, &mut hc, made, Err(checks::why::TAKE_REACH));
        assert!(matches!(far, Take::Refuse { why: Some(_), count: 1, .. }), "{far:?}");
        assert!(host.world.peek(made).is_some_and(|s| !s.deleted()), "a refusal takes nothing from the world");
        assert_eq!(settle_pickup(&mut guest, held, false), 0);
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "the guest has only what it had");
        // No such drop: unknown, nothing granted.
        assert_eq!(answer(&mut host, &mut hc, FormId(0xFF00_7777), Ok(())), Take::Unknown);
    }

    #[test]
    fn two_players_grabbing_one_item_at_once_leave_it_with_exactly_one() {
        let e = damaged(0.41);
        let mut hc = checks::HostChecks::default();
        for first_is_a in [true, false] {
            let (mut host, mut dropper) = (carrying(&[]), carrying(&[(e, 1)]));
            let d = drop_by_hand(&mut dropper, 1, &e);
            let made = guest_drop_to_host(&dropper, &mut host, d);
            let (mut a, mut b) = (carrying(&[]), carrying(&[]));
            host_shows_to(&host, made, &mut a);
            host_shows_to(&host, made, &mut b);
            // Both games pick it up before either hears from the host.
            let (held_a, held_b) = (guest_grabs(&mut a, made), guest_grabs(&mut b, made));
            // The host decides in the order the requests came.
            let order = if first_is_a { [0, 1] } else { [1, 0] };
            let mut got = [0, 0];
            let (mut held, mut held_for) = ([Some(held_a), Some(held_b)], [0, 0]);
            for who in order {
                let verdict = answer(&mut host, &mut hc, made, Ok(()));
                held_for[who] = i32::from(matches!(verdict, Take::Grant { .. }));
                let h = held[who].take().unwrap();
                got[who] = settle_pickup(if who == 0 { &mut a } else { &mut b }, h, held_for[who] == 1);
            }
            assert_eq!(got.iter().sum::<i32>(), 1, "exactly one got it");
            assert_eq!(got[usize::from(first_is_a)], 0, "the one asked second got nothing");
            assert_eq!(gun_groups(&a).len() + gun_groups(&b).len(), 1);
        }
    }

    #[test]
    fn the_hosts_own_pickup_first_refuses_a_guest_and_a_resent_request_is_refused_not_granted_again() {
        let e = damaged(0.41);
        let (mut host, mut dropper, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let mut hc = checks::HostChecks::default();
        let d = drop_by_hand(&mut dropper, 1, &e);
        let made = guest_drop_to_host(&dropper, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let held = guest_grabs(&mut guest, made);
        // The host's player picked it up a moment before the guest's request arrived.
        pick_up(&mut host, made);
        let Take::Refuse { why: None, base, count, data } = answer(&mut host, &mut hc, made, Ok(())) else { panic!("refused as taken") };
        assert_eq!((base, count, data), (GUN, 1, data_of(&e)));
        assert_eq!(settle_pickup(&mut guest, held, false), 0);
        assert_eq!((gun_groups(&host), gun_groups(&guest)), (vec![(e, 1)], vec![]), "one copy, the host's");
        // The same request again (resent, replayed): still refused; the unit is not granted twice.
        assert!(matches!(answer(&mut host, &mut hc, made, Ok(())), Take::Refuse { why: None, .. }));
        // Granted once: a second request for the same item by the winner is refused too.
        let (mut host, mut dropper) = (carrying(&[]), carrying(&[(e, 1)]));
        let d = drop_by_hand(&mut dropper, 1, &e);
        let made = guest_drop_to_host(&dropper, &mut host, d);
        assert_eq!(answer(&mut host, &mut hc, made, Ok(())), Take::Grant { count: 1 });
        assert!(matches!(answer(&mut host, &mut hc, made, Ok(())), Take::Refuse { why: None, .. }), "a replayed pickup grants nothing");
    }

    #[test]
    fn what_is_held_is_the_picked_up_unit_and_no_other_of_the_row() {
        // The guest carries a sound gun it wears, a sound owned one and a sound plain one;
        // it picks up a sound owned one: exactly such a unit is held, and the equipped
        // group stays between the plain stack (always first) and the owned one.
        let owned = Extra { owner: Some(FormId(0x13BA3)), ..Default::default() };
        let worn = Extra { equipped: true, ..Default::default() };
        let mut g = carrying(&[(worn, 1), (Extra::default(), 1), (owned, 2)]);
        let plain = Extra::default();
        assert_eq!(gun_groups(&g), vec![(plain, 1), (worn, 1), (owned, 2)]);
        let held = hold_pickup(&mut g, FormId(GUN), &owned, 1, 5.0).expect("held");
        assert_eq!((held.extra, held.count, held.at), (owned, 1, 5.0));
        let left = gun_groups(&g);
        assert_eq!(left, vec![(plain, 1), (worn, 1), (owned, 1)], "only the owned count changes");
        assert!(g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().is_equipped(FormId(GUN)));
        // Only an equipped unit in that row: nothing is held and the equipped unit stays untouched.
        let mut only_worn = carrying(&[(worn, 1)]);
        assert_eq!(hold_pickup(&mut only_worn, FormId(GUN), &Extra::default(), 1, 0.0), None);
        assert_eq!(gun_groups(&only_worn), vec![(worn, 1)]);
        assert!(only_worn.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().is_equipped(FormId(GUN)));
        // More asked than the inventory has: what there is.
        let mut g = carrying(&[(owned, 1)]);
        assert_eq!(hold_pickup(&mut g, FormId(GUN), &owned, 3, 0.0).map(|h| h.count), Some(1));
        assert_eq!(hold_pickup(&mut g, FormId(GUN), &owned, 3, 0.0), None, "nothing left to hold");
    }

    #[test]
    fn an_older_hosts_clone_refusal_preserves_the_guests_own_item() {
        let mut guest = carrying(&[]);
        let alias = FormId(HOST_CLONE);
        let mut item = guest.forms.bases[&FormId(GUN)].clone();
        item.id = alias;
        guest.forms.upsert_runtime_base(item);
        let extra = damaged(0.41);
        guest.world.add_item_extra(FormId::PLAYER_REF, alias, 1, extra).unwrap();

        guest_refused(&mut Repl::default(), &mut guest, FormId::FIRST_DYNAMIC.0, alias.0, 1, &data_of(&extra));

        assert_eq!(guest.world.item_count(FormId::PLAYER_REF, alias).unwrap(), 1);
    }

    #[test]
    fn unknown_pickup_refusal_drops_held_units_and_leaves_inventory_alone() {
        let e = damaged(0.41);
        let (mut host, mut guest) = (carrying(&[]), carrying(&[(e, 1)]));
        let mut hc = checks::HostChecks::default();
        let unknown = 0xFF00_7777;
        assert_eq!(answer(&mut host, &mut hc, FormId(unknown), Ok(())), Take::Unknown);
        // Host answers `Take::Unknown` with `Loose::Refused { reference, base: 0, count: 0, data: default }`.
        // When the guest holds units for that reference, the refusal discards the held pickup
        // (so the guest does not keep an item the host did not recognize) while preserving its own items.
        let mut r = Repl::default();
        r.held.insert(unknown, Held { base: FormId(GUN), extra: e, count: 1, at: 1.0 });
        guest_refused(&mut r, &mut guest, unknown, 0, 0, &ItemData::default());
        assert!(r.held.is_empty(), "held entry cleared on unknown refusal");
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "guest's own carried unit stays untouched");
        // When nothing is held for that reference, the zero-count refusal is a harmless no-op.
        guest_refused(&mut r, &mut guest, unknown, 0, 0, &ItemData::default());
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "no-op when not held");
    }

    /// A host's object moving (#5002, the tumbleweeds) is followed, not corrected: a new
    /// place counts as a correction only when this game's copy is not where the host last
    /// put it.
    #[test]
    fn a_host_object_moving_is_followed_not_corrected() {
        let mut forms = fnv_sim::forms::FormStore::default();
        let base = FormId(0x000C_D5AE);
        forms.bases.insert(base, fnv_sim::forms::BaseForm { id: base, sig: *b"ACTI", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: fnv_sim::forms::BaseData::Activator });
        forms.sigs.insert(base, *b"ACTI");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let rf = 0xFF00_0001;
        sim.world.place_as(FormId(rf), base, None, [0.0; 3], [0.0; 3]).unwrap();
        let place = |x: f32| Change { reference: rf, value: Value::Place { cell: 0, pos: [x, 0.0, 0.0], rot: [0.0; 3], scale: 0.0 } };
        let mut heard = HashMap::new();
        assert!(!followed_place(&heard, &sim, &place(10.0)), "nothing heard yet: the first place may put it right");
        heard.insert(rf, place(0.0).value);
        assert!(followed_place(&heard, &sim, &place(10.0)), "still where the host put it: the host's object moving");
        sim.world.get(FormId(rf)).unwrap().pos = [3.0, 0.0, 0.0];
        assert!(!followed_place(&heard, &sim, &place(10.0)), "moved here since: a correction");
        assert!(!followed_place(&heard, &sim, &Change { reference: rf, value: Value::Open(true) }), "only places");
    }

    /// A weapon the host's NPC dropped as it died (`World::drop_death_weapon`, marked as
    /// shared in a host's world) goes to a guest once, whole, at the host's place; the guest
    /// makes it there as the same reference and it lies at the host's z, not at chest
    /// height of its own. A pickup anywhere is the host world's `deleted`, which goes to
    /// the guest too, so it is gone for everyone. An unshared one (a game's own) never goes.
    #[test]
    fn a_hosts_death_drop_reaches_a_guest_once_and_a_pickup_takes_it_for_all() {
        use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::forms::FormStore::default();
        let base = FormId(0x0001_3DEA);
        let item = Item {
            kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        forms.bases.insert(base, BaseForm { id: base, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(base, *b"WEAP");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (mut host, mut guest) = (make(), make());
        let (lying, ours) = (FormId(0xFF00_0001), FormId(0xFF00_0002));
        // Dropped from a corpse's hand at chest height, settled on the floor at z 12.
        host.world.place_as(lying, base, None, [100.0, 50.0, 12.0], [0.0; 3]).unwrap();
        host.world.get(lying).unwrap().player_drop = true;
        host.world.place_as(ours, base, None, [0.0; 3], [0.0; 3]).unwrap();
        let values = |sim: &nvf_play::sim::SimState, rf: FormId| world_values(&sim.world, rf, false);
        assert!(values(&host, ours).unwrap().iter().all(|v| !matches!(v, Value::Item { .. })), "an unshared drop is the game's own: it never goes");
        let mut shadow = Shadow::default();
        let area = [lying, ours];
        let sent = guest_changes(&mut shadow, &area, &BTreeSet::new(), |rf| values(&host, rf), |_, _| false);
        let items: Vec<&Change> = sent.iter().filter(|c| matches!(c.value, Value::Item { .. })).collect();
        assert_eq!(items.len(), 1, "once");
        assert_eq!(items[0].reference, lying.0);
        assert!(guest_changes(&mut shadow, &area, &BTreeSet::new(), |rf| values(&host, rf), |_, _| false).is_empty(), "and not again while it lies still");
        // The guest's game receives it.
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for c in &sent {
            super::apply(&mut guest, &mut slow, c, None, &mut commands, false);
        }
        let there = guest.world.peek(lying).expect("made on the guest as the same reference");
        assert_eq!((there.base, there.pos, there.player_drop, there.deleted()), (base, [100.0, 50.0, 12.0], true, false), "resting at the host's spot, shared");
        assert!(guest.world.peek(ours).is_none(), "the unshared one is not on the guest");
        // Someone takes it: the host's world has it deleted, and the guest hears so.
        host.world.set_deleted(lying, true).unwrap();
        let sent = guest_changes(&mut shadow, &area, &BTreeSet::new(), |rf| values(&host, rf), |_, _| false);
        for c in &sent {
            super::apply(&mut guest, &mut slow, c, None, &mut commands, false);
        }
        assert!(guest.world.peek(lying).is_some_and(|s| s.deleted()), "gone for the guest too");
    }

    #[test]
    fn auto_pickup_grants_only_once_or_leaves_one_world_item_if_the_reply_is_full() {
        for queued in [false, true] {
            let (mut host, _) = two_worlds();
            let mine = host.world.place(FormId(0x4300), Some(FormId(0x200)), [0.0; 3], [0.0; 3], 1).unwrap();
            host.world.get(mine).unwrap().extra.owner = Some(FormId(0x777));
            let peer = checks::Guest { space: super::super::space_of_ref(&host.world, mine), feet: [0.0; 3] };
            let mut refreshed = Vec::new();
            host_disarms(&mut host, &mut refreshed, Some(&peer), mine, true, |answer| {
                assert_eq!(answer, repl::Trap::Disarmed { reference: mine.0, item: 0x433C, owner: 0x777 });
                queued
            }).unwrap();
            assert_eq!(refreshed.len(), 1 + usize::from(!queued));
            assert_eq!(host.world.created().filter(|(_, s)| s.player_drop).count(), usize::from(!queued));
            assert!(host_disarms(&mut host, &mut refreshed, Some(&peer), mine, true, |_| panic!("no second grant")).is_err());
        }
    }

    /// #6100: a mine of the host's world a guest disarms (and then picks up) is gone in the
    /// host's world too, and so for every other guest; the guest's own items are never
    /// asked of the host. Before, the host's copy stayed armed and the guest's stand-in
    /// set it off there.
    #[test]
    fn a_mine_a_guest_disarms_is_gone_in_the_hosts_world_too() {
        use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::forms::FormStore::default();
        let (weapon, proj) = (FormId(0x0000_4001), FormId(0x0000_4002));
        let item = Item {
            kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: true, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        forms.bases.insert(weapon, BaseForm { id: weapon, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(weapon, *b"WEAP");
        let mine_base = BaseData::Projectile { item: Some(weapon), can_be_disabled: true };
        forms.bases.insert(proj, BaseForm { id: proj, sig: *b"PROJ", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: mine_base });
        forms.sigs.insert(proj, *b"PROJ");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (mut host, mut guest, mut other) = (make(), make(), make());
        // A mine the host's world made (a thrown one at rest), as every game has it.
        let mine = FormId(0xFF00_0010);
        for g in [&mut host, &mut guest, &mut other] {
            g.world.place_as(mine, proj, None, [10.0, 0.0, 0.0], [0.0; 3]).unwrap();
        }
        let mut refreshed = Vec::new();
        host.world.get(mine).unwrap().extra.owner = Some(FormId(0xFF00_0000));
        let mut peer = checks::Guest { space: super::super::space_of_ref(&host.world, mine), feet: [5000.0; 3] };
        for pick_up in [false, true] {
            assert_eq!(host_disarms(&mut host, &mut refreshed, Some(&peer), mine, pick_up, |_| panic!("no grant")), Err(checks::why::DISARM_REACH));
            assert!(live_mine(&host.world, mine));
            assert!(!host.world.created().any(|(_, s)| s.player_drop));
        }
        peer.feet = [10.0, 0.0, 0.0];
        host_disarms(&mut host, &mut refreshed, Some(&peer), mine, false, |answer| {
            assert_eq!(answer, repl::Trap::Disarmed { reference: mine.0, item: 0, owner: 0 });
            true
        }).unwrap();
        assert!(!live_mine(&host.world, mine));
        assert!(host_disarms(&mut host, &mut refreshed, Some(&peer), mine, true, |_| panic!("no second grant")).is_err());
        let drops: Vec<_> = host.world.created().filter(|(_, s)| s.player_drop && !s.deleted()).map(|(id, _)| id).collect();
        assert_eq!(drops.len(), 1);
        assert_eq!(refreshed, [mine.0, drops[0].0]);
        assert_eq!(host.world.peek(drops[0]).unwrap().extra.owner, None);
        send_to_guest(&host, &mut guest, &[mine, drops[0]]);
        assert!(!live_mine(&guest.world, mine));
        assert_eq!(guest.world.peek(drops[0]).unwrap().base, weapon);
        // Its gone state goes to the other guests (a mine is no per-player loot).
        let mut shadow = Shadow::default();
        let sent = guest_changes(&mut shadow, &[mine], &BTreeSet::new(), |rf| world_values(&host.world, rf, false), |_, _| false);
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for c in &sent {
            super::apply(&mut other, &mut slow, c, None, &mut commands, false);
        }
        assert!(!live_mine(&other.world, mine), "gone for the other guest too");
    }

    /// #6098: a dropped item of the host's world that a guest's game makes (its
    /// `Value::Item`) is never sent back as the guest's own drop, even when the host's
    /// world numbers it where the guest numbers its own ([`GUEST_CREATED`] and up); the
    /// guest's own drop is sent, once. Before, each such host item went back to the host
    /// as a new drop and was made there again.
    #[test]
    fn a_hosts_dropped_item_is_never_sent_back_as_the_guests_drop() {
        use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::forms::FormStore::default();
        let base = FormId(0x0001_3DEA);
        let item = Item {
            kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        forms.bases.insert(base, BaseForm { id: base, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(base, *b"WEAP");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut guest = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        guest.world.number_created_from(GUEST_CREATED + 0x1000);
        // The host's dropped item, numbered in the guest's range by the host's own counter.
        let hosts = FormId(GUEST_CREATED + 0x300);
        let heard = Change { reference: hosts.0, value: Value::Item { base: base.0, count: 1, cell: 0, pos: [1.0, 2.0, 3.0], rot: [0.0; 3], data: ItemData::default() } };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(super::apply(&mut guest, &mut HashMap::new(), &heard, None, &mut commands, false));
        let host_items = BTreeSet::from([hosts.0]);
        // The guest's own drop.
        let own = guest.world.place(base, None, [5.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(own).unwrap().player_drop = true;
        let sent: Vec<FormId> = own_drops(&guest.world, &BTreeSet::new(), &host_items).iter().map(|d| d.0).collect();
        assert_eq!(sent, [own], "only the guest's own drop goes to the host");
        assert!(own_drops(&guest.world, &BTreeSet::from([own.0]), &host_items).is_empty(), "once");
    }

    /// #6225: a player's drop the host's stream makes here (`Value::Item`) gets its collision
    /// and drawing at once; before, it hung where it was made until the cell loaded again.
    #[test]
    fn a_players_drop_made_by_the_hosts_stream_gets_its_collision_at_once() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let hosts = FormId(0xFF00_0123);
        let heard = Change { reference: hosts.0, value: Value::Item { base: GUN, count: 1, cell: 0, pos: [1.0, 2.0, 3.0], rot: [0.0; 3], data: ItemData::default() } };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(apply_heard(&mut guest, &mut r, &heard, None, &mut commands));
        assert!(guest.world.peek(hosts).is_some_and(|s| s.player_drop && !s.deleted()));
        assert_eq!(r.refreshed, [hosts.0], "its collision and drawing follow");
    }

    /// #6225: a guest's own drop taking the host's number (`Loose::Made`): the copy it
    /// retires loses its collision and the one it makes gets it, at once.
    #[test]
    fn a_guests_drop_taking_the_hosts_number_refreshes_both_copies() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let local = guest.world.place(FormId(GUN), None, [4.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(local).unwrap().player_drop = true;
        let hosts = FormId(0xFF00_0456);
        let mut moved = Vec::new();
        assert!(guest_made(&mut r, &mut guest, local, hosts, &mut moved));
        assert!(guest.world.peek(local).is_some_and(|s| s.deleted()), "retired");
        assert!(guest.world.peek(hosts).is_some_and(|s| s.player_drop && !s.deleted() && s.pos == [4.0; 3]), "made where it lay");
        assert_eq!(r.refreshed, [local.0, hosts.0]);
        assert_eq!(moved, [hosts.0]);
        // Taken back here before the host made it: nothing to retire, the host is told.
        let _ = guest.world.set_deleted(hosts, true);
        assert!(!guest_made(&mut r, &mut guest, hosts, FormId(0xFF00_0789), &mut moved));
    }

    /// #6225: a drop, pickup or answer a full stream refuses goes again, once, after the
    /// stream takes items again, and before any later one to the same player; another
    /// player's are not held up.
    #[test]
    fn a_refused_loose_message_goes_again_once_in_order() {
        let mut out = LooseOut::default();
        let mut got: Vec<(Option<u8>, Vec<u8>)> = Vec::new();
        let mut full = true;
        let push = |got: &mut Vec<(Option<u8>, Vec<u8>)>, full: bool, to: Option<u8>, item: Vec<u8>| {
            if full && to == Some(1) {
                return false;
            }
            got.push((to, item));
            true
        };
        out.send(Some(1), vec![1], |to, i| push(&mut got, full, to, i));
        out.send(Some(1), vec![2], |to, i| push(&mut got, full, to, i));
        out.send(Some(2), vec![3], |to, i| push(&mut got, full, to, i));
        assert_eq!(got, [(Some(2), vec![3])], "another player's goes at once");
        out.flush(|to, i| push(&mut got, full, to, i));
        assert_eq!(got.len(), 1, "still full: none goes");
        full = false;
        out.send(Some(1), vec![4], |to, i| push(&mut got, full, to, i));
        assert_eq!(got.len(), 1, "a later one waits behind the refused");
        out.flush(|to, i| push(&mut got, full, to, i));
        out.flush(|to, i| push(&mut got, full, to, i));
        assert_eq!(got, [(Some(2), vec![3]), (Some(1), vec![1]), (Some(1), vec![2]), (Some(1), vec![4])], "once each, in order");
    }

    /// #6225: a guest's pickup the host has not answered is not undone by the host's older
    /// word that the item still lies there (a digest's resend): before, it lay there again
    /// and could be taken a second time. Once answered, the host's word holds again.
    #[test]
    fn a_guests_pickup_is_not_undone_by_the_hosts_older_word() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let shared = FormId(0xFF00_0321);
        let heard = Change { reference: shared.0, value: Value::Item { base: GUN, count: 1, cell: 0, pos: [1.0; 3], rot: [0.0; 3], data: ItemData::default() } };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(apply_heard(&mut guest, &mut r, &heard, None, &mut commands));
        // This player takes it: out of the world, held until the host answers.
        let _ = guest.world.set_deleted(shared, true);
        r.held.insert(shared.0, Held { base: FormId(GUN), extra: Default::default(), count: 1, at: 0.0 });
        let older = Change { reference: shared.0, value: Value::Enabled { enabled: true, deleted: false } };
        assert!(!apply_heard(&mut guest, &mut r, &older, None, &mut commands));
        assert!(guest.world.peek(shared).is_some_and(|s| s.deleted()), "still taken");
        // Refused (another player was first): the host's word that it lies holds.
        r.held.remove(&shared.0);
        assert!(apply_heard(&mut guest, &mut r, &older, None, &mut commands));
        assert!(guest.world.peek(shared).is_some_and(|s| !s.deleted()));
    }

    /// The snapshot lag over a host started again: its clock counts from zero, so without
    /// the reset every round reads the old run's lead (124204 ms).
    #[test]
    fn the_snapshot_lag_starts_again_with_the_host() {
        let mut floor = None;
        // The old host's run, 130 s in when the guest started: rounds 2-6 ms late.
        assert_eq!(snapshot_lag(&mut floor, 1_000, 130_000), 0.0);
        assert_eq!(snapshot_lag(&mut floor, 2_006, 131_000), 6.0);
        // The new run's clock starts again; the guest's goes on.
        assert_eq!(snapshot_lag(&mut floor, 3_000, 5), 131_995.0, "over the old run's floor");
        floor = None;
        assert_eq!(snapshot_lag(&mut floor, 3_000, 5), 0.0);
        assert_eq!(snapshot_lag(&mut floor, 4_003, 1_005), 3.0);
    }

    /// A script that moves the host to the same spot again and again is one summon for
    /// the guests; a move elsewhere is another.
    #[test]
    fn the_same_spot_again_is_one_summon() {
        let at = |interior, world, x: f32| Effect::Summon { interior, world, pos: [x, 0.0, 0.0], yaw: 0.0 };
        assert!(same_summon(&at(0x1555FD, 0, 0.0), &at(0x1555FD, 0, 30.0)));
        assert!(!same_summon(&at(0x1555FD, 0, 0.0), &at(0x1555FD, 0, 300.0)), "farther than a step");
        assert!(!same_summon(&at(0x1555FD, 0, 0.0), &at(0, 0xDA726, 0.0)), "another place");
        assert!(!same_summon(&at(0x1555FD, 0, 0.0), &Effect::Rules { friendly_fire: true }));
    }

    /// The same move again within a moment is the same trip, taken or not (13 moves to one
    /// spot in one second, each "player 2 too far"); later, or elsewhere, it is a new one.
    #[test]
    fn the_same_move_again_soon_is_one_trip() {
        let at = |x: f32| Effect::Summon { interior: 0x1555FD, world: 0, pos: [x, 0.0, 0.0], yaw: 0.0 };
        assert!(again(0.02, &at(0.0), &at(0.0)));
        assert!(again(1.9, &at(0.0), &at(10.0)));
        assert!(!again(2.5, &at(0.0), &at(0.0)), "a later move is another trip");
        assert!(!again(0.1, &at(0.0), &at(500.0)), "a move elsewhere is another trip");
    }

    #[test]
    fn a_resting_bone_reaches_a_guest_as_the_host_has_it() {
        // 90 degrees about z, then 30 about x (as `ragdoll`'s test), at a point.
        let (s, c) = 30f32.to_radians().sin_cos();
        let i = fnv_collide::Iso { translation: [120.0, -40.0, 66.0], rotation: [0.0, -c, s, 1.0, 0.0, 0.0, 0.0, s, c] };
        let back = iso_of_bone(&pose_bone(&i));
        assert_eq!(back.translation, i.translation);
        assert!(back.rotation.iter().zip(&i.rotation).all(|(a, b)| (a - b).abs() < 2e-4), "{:?}", back.rotation);
    }

    /// A script's move of the host takes the guests within sight of where it stood
    /// [design], not one in another place or farther; with no place known for
    /// the host, every guest, as before.
    #[test]
    fn a_scripted_move_takes_the_guests_within_sight() {
        let here = Place::Interior(0x0001_2345);
        let guests = [(0u8, here, [500.0, 0.0, 0.0], 0.0), (1, here, [3000.0, 0.0, 0.0], 0.0), (2, Place::Exterior(0xDA726), [0.0; 3], 0.0)];
        assert_eq!(near_guests(Some((here, [0.0; 3])), &guests), (vec![0], vec![1, 2]));
        assert_eq!(near_guests(None, &guests).0, vec![0, 1, 2]);
    }

    /// A host's scripted move into a locked interior (the Lucky 38 elevators to the
    /// penthouse) strands only a guest the host left in its own place; a far guest in
    /// another worldspace or cell (5000+ units off) was never with it and is left alone.
    #[test]
    fn a_scripted_move_strands_only_guests_left_in_the_hosts_place() {
        let (outside, far_world, building) = (Place::Exterior(0x0000_0A11), Place::Exterior(0x0000_0B2D), Place::Interior(0x0001_2345));
        let guests: Vec<GuestAt> = vec![(0, outside, [4000.0, 0.0, 0.0], 0.0), (1, far_world, [9000.0, 0.0, 0.0], 0.0), (2, building, [6000.0, 0.0, 0.0], 0.0)];
        let host = Some((outside, [0.0; 3]));
        let (near, far) = near_guests(host, &guests);
        assert!(near.is_empty());
        assert_eq!(left_with_host(host, far, &guests), (vec![0], vec![1, 2]), "only the one left in the host's own place can be stranded (#5364 kept)");
        assert_eq!(left_with_host(None, vec![0, 1, 2], &guests).0, vec![0, 1, 2], "no place known: as before");
    }

    /// A second scripted move while a summoned guest still loads (it reports its old
    /// place): the guest counts as at the first summon's place, so it is not left alone at
    /// B while the host is at C.
    #[test]
    fn a_second_move_while_a_guest_loads_takes_it_along() {
        let (old, b) = (Place::Exterior(0x0000_0B2D), Place::Interior(0x0001_2345));
        let guests: Vec<GuestAt> = vec![(0, old, [9000.0, 0.0, 0.0], 0.0)];
        let mut summoned = HashMap::new();
        summoned.insert(0u8, (10.0f32, Effect::Summon { interior: 0x0001_2345, world: 0, pos: [100.0, 0.0, 0.0], yaw: 0.0 }));
        let host_at_b = Some((b, [100.0, 0.0, 0.0]));
        let now = settled_guests(&guests, &summoned, &BTreeSet::new(), 12.0);
        assert_eq!(now[0].1, b, "loading: at the summon's place");
        assert_eq!(near_guests(host_at_b, &now).0, vec![0], "so near the host at B, and taken along");
        let late = settled_guests(&guests, &summoned, &BTreeSet::new(), 10.0 + SUMMON_SETTLE + 1.0);
        assert_eq!(late[0].1, old, "after the settle time: as it reports");
        assert_eq!(settled_guests(&guests, &HashMap::new(), &BTreeSet::new(), 12.0), guests, "never summoned: as reported");
        // Arrived at B at 13 s and walked on into another cell: it reports where it is.
        let walked_on: Vec<GuestAt> = vec![(0, Place::Interior(0x0001_9999), [5.0, 0.0, 0.0], 0.0)];
        let arrived: BTreeSet<u8> = [0u8].into();
        assert_eq!(settled_guests(&walked_on, &summoned, &arrived, 14.0), walked_on, "arrived: its own place, not the summon's");
        assert_eq!(settled_guests(&walked_on, &summoned, &BTreeSet::new(), 14.0)[0].1, b, "not yet seen there: still the summon's");
    }

    /// Within one worldspace the place is the same before and after a summon, so only the
    /// feet say the guest has arrived: a guest summoned across the Mojave still reports
    /// its old spot on the next frame and must not count as arrived.
    #[test]
    fn a_guest_summoned_within_a_worldspace_has_arrived_only_at_the_spot() {
        let world = Place::Exterior(0x0000_0B2D);
        let summon = Effect::Summon { interior: 0, world: 0x0000_0B2D, pos: [50000.0, 0.0, 0.0], yaw: 0.0 };
        assert!(!has_arrived(&summon, world, [0.0, 0.0, 0.0]), "same worldspace, still at the old spot");
        assert!(has_arrived(&summon, world, [50100.0, 50.0, 0.0]), "beside the spot");
        assert!(!has_arrived(&summon, Place::Interior(0x0001_2345), [50000.0, 0.0, 0.0]), "another place");
        let guests: Vec<GuestAt> = vec![(0, world, [0.0; 3], 0.0)];
        let mut summoned = HashMap::new();
        summoned.insert(0u8, (10.0f32, summon));
        let now = settled_guests(&guests, &summoned, &BTreeSet::new(), 11.0);
        assert_eq!(now[0].2, [50000.0, 0.0, 0.0], "not arrived: placed at the spot, so a second move finds it there");
    }

    fn open_values(_: FormId) -> Option<Vec<Value>> {
        Some(vec![Value::Open(true)])
    }

    /// A thrown mine the guest's physics let settle lower than the host's world holds it is
    /// no desync: the digest had held its place, so the host sent it again every round and
    /// the guest's physics moved it back (the host's log: "Frag Mine 0xFF000003 ... sent
    /// again" every digest).
    #[test]
    fn a_mine_settling_elsewhere_in_the_guests_physics_is_not_out_of_step() {
        let mine = FormId(0xFF00_0003);
        let host_values = vec![
            Value::Exists { base: 0x4300, cell: 0x200, pos: [-60179.8, -53586.3, 5780.2], rot: [0.0; 3] },
            Value::Enabled { enabled: true, deleted: false },
            Value::Place { cell: 0x200, pos: [-60179.8, -53586.3, 5780.2], rot: [0.0; 3], scale: 0.0 },
        ];
        let settled = vec![
            Value::Exists { base: 0x4300, cell: 0x200, pos: [-60180.5, -53586.2, 5776.5], rot: [0.1, 0.0, 0.0] },
            Value::Enabled { enabled: true, deleted: false },
            Value::Place { cell: 0x200, pos: [-60180.5, -53586.2, 5776.5], rot: [0.1, 0.0, 0.0], scale: 0.0 },
        ];
        let theirs = digest_of_ref(mine, &settled);
        let values = |_: FormId| Some(host_values.clone());
        assert!(out_of_step(&[(mine.0, theirs)], &HashMap::new(), 100.0, values).is_empty());
        // The mine gone on the host and not on the guest is.
        let gone = |_: FormId| Some(vec![Value::Exists { base: 0x4300, cell: 0x200, pos: [0.0; 3], rot: [0.0; 3] }, Value::Enabled { enabled: false, deleted: true }]);
        assert_eq!(out_of_step(&[(mine.0, theirs)], &HashMap::new(), 100.0, gone).len(), 1);
        // A plugin's reference out of place still is one.
        let book = FormId(0x1234);
        let (here, there) = ([Value::Place { cell: 1, pos: [0.0; 3], rot: [0.0; 3], scale: 0.0 }], [Value::Place { cell: 1, pos: [5.0, 0.0, 0.0], rot: [0.0; 3], scale: 0.0 }]);
        assert_ne!(digest_of_ref(book, &here), digest_of_ref(book, &there));
    }

    /// A digest of 300 references the guest holds unlike the host goes in three items;
    /// all three are the first round (not only the first item), and the excess over the
    /// resend cap waits and goes in the next second, none of it counted against the guest.
    #[test]
    fn a_first_digest_of_many_references_is_one_round_and_no_bad_message() {
        let mut r = Repl::default();
        let mut hc = checks::HostChecks::default();
        let d = Digest { refs: (1..=300u32).map(|x| (x, 0)).collect() };
        let items = repl::pack_digest(&d, ITEM);
        assert_eq!(items.len(), 3, "more than 124 references: more than one item");
        r.starting.insert(1);
        for (i, item) in items.iter().enumerate() {
            let d = repl::unpack_digest(item).unwrap();
            host_digest(&mut r, &mut hc, 1, &d, 10.0 + i as f32 * 0.05, open_values, |_| String::new());
        }
        assert_eq!(r.desyncs, 0, "the later items are in the first round");
        assert_eq!(r.start_fixes, u64::from(checks::FORCED_PER_SECOND));
        assert_eq!(hc.total(), 0, "nothing refused");
        assert!(hc.bad.is_empty(), "no bad message");
        drain_start_backlog(&mut r, &mut hc, 10.5, open_values, |_| String::new());
        assert_eq!(r.start_fixes, u64::from(checks::FORCED_PER_SECOND), "still the same second");
        drain_start_backlog(&mut r, &mut hc, 11.2, open_values, |_| String::new());
        assert_eq!(r.start_fixes, 300);
        assert!(r.start_backlog.is_empty());
        assert_eq!(r.forced.get(&1).map(|f| f.len()), Some(300));
        // The round is over: the same again is desyncs, and past the cap a refusal.
        r.forced.clear();
        let first = repl::unpack_digest(&items[0]).unwrap();
        host_digest(&mut r, &mut hc, 1, &first, 20.0, open_values, |_| String::new());
        assert_eq!(r.desyncs, 124);
        let more = repl::unpack_digest(&items[1]).unwrap();
        host_digest(&mut r, &mut hc, 1, &more, 20.1, open_values, |_| String::new());
        let last = repl::unpack_digest(&items[2]).unwrap();
        host_digest(&mut r, &mut hc, 1, &last, 20.2, open_values, |_| String::new());
        assert_eq!(r.desyncs, u64::from(checks::FORCED_PER_SECOND));
        assert_eq!(r.start_fixes, 300);
        assert_eq!(hc.total(), 1, "past the cap outside a first round: refused");
    }

    /// The host's side of one guest's stream, as `host_side` keeps it: what was sent, when,
    /// what a digest found out of step, and whether its first digest has come.
    #[derive(Default)]
    struct Stream {
        shadow: Shadow,
        sent_at: HashMap<u32, f32>,
        forced: BTreeSet<u32>,
        starting: bool,
        desyncs: u32,
        start_fixes: u32,
    }

    type Refs = std::collections::BTreeMap<u32, Vec<Value>>;

    fn digest(world: &Refs) -> Vec<(u32, u32)> {
        world.iter().map(|(&r, v)| (r, repl::digest_of(v))).collect()
    }

    fn apply(world: &mut Refs, changes: &[Change]) {
        for c in changes {
            let vals = world.entry(c.reference).or_default();
            vals.retain(|v| v.comp() != c.value.comp());
            vals.push(c.value.clone());
        }
    }

    impl Stream {
        /// The stream starts again (`Event::RelReset`), or a syncing screen asks.
        fn restart(&mut self, first_digest_to_come: bool) {
            self.shadow.clear();
            self.sent_at.clear();
            self.starting |= first_digest_to_come;
        }

        /// A digest heard, as `host_side` judges it.
        fn heard(&mut self, d: &[(u32, u32)], host: &Refs, now: f32) {
            let starting = std::mem::take(&mut self.starting);
            for (reference, _) in out_of_step(d, &self.sent_at, now, |rf| host.get(&rf.0).cloned()) {
                if starting {
                    self.start_fixes += 1;
                } else {
                    self.desyncs += 1;
                }
                self.shadow.forget(reference);
                self.forced.insert(reference);
            }
        }

        /// One tick's changes to the guest, as `host_side` sends them.
        fn tick(&mut self, area: &[u32], host: &Refs, authored: &Refs, now: f32) -> Vec<Change> {
            let area: Vec<FormId> = area.iter().map(|&r| FormId(r)).collect();
            let forced = std::mem::take(&mut self.forced);
            let changes = guest_changes(&mut self.shadow, &area, &forced, |rf| host.get(&rf.0).cloned(), |rf, v| authored.get(&rf.0).is_some_and(|a| a.contains(v)));
            for c in &changes {
                self.sent_at.insert(c.reference, now);
            }
            changes
        }
    }

    /// Three, four and six players: the guests join one after another, each through its
    /// syncing screen (its digest first, then its ask, answered after a sweep), the last
    /// with a save whose loose books lie elsewhere (its own physics settled them its own
    /// way). The host never moved those books, so no sweep names them: the first digest's
    /// resend has to reach the guest anyway. Every guest ends holding the host's world, and
    /// no digest after the first finds anything out of step (the third player's books
    /// were flagged twice, 3 s apart, before the fix).
    #[test]
    fn a_late_guest_with_its_own_save_ends_in_step() {
        let place = |x: f32| Value::Place { cell: 0x100, pos: [x, 0.0, 0.0], rot: [0.0; 3], scale: 0.0 };
        let on = Value::Enabled { enabled: true, deleted: false };
        // The plugins' world: three books, a door, a lamp.
        let authored: Refs = (1..=5u32).map(|r| (r, vec![on.clone(), place(r as f32 * 10.0)])).collect();
        // The host's: it opened the door and moved the lamp (its sweep names those two).
        let mut host = authored.clone();
        host.insert(4, vec![on.clone(), place(40.0), Value::Open(true)]);
        host.insert(5, vec![on.clone(), place(55.0)]);
        let host_changed = [4u32, 5];
        for players in [3usize, 4, 6] {
            let guests = players - 1;
            let mut streams: Vec<Stream> = (0..guests).map(|_| Stream::default()).collect();
            let mut worlds: Vec<Refs> = (0..guests)
                .map(|g| {
                    let mut w = authored.clone();
                    if g == guests - 1 {
                        for b in 1..=3u32 {
                            w.insert(b, vec![on.clone(), place(b as f32 * 10.0 + 3.5)]);
                        }
                    }
                    w
                })
                .collect();
            let mut now = 0.0f32;
            for g in 0..guests {
                // It joins: the stream starts, the area goes at a sweep.
                now += 5.0;
                streams[g].restart(true);
                let c = streams[g].tick(&host_changed, &host, &authored, now);
                apply(&mut worlds[g], &c);
                // Its syncing screen: its digest, then its ask; the sweep, then the answer.
                now += 0.5;
                let d = digest(&worlds[g]);
                streams[g].heard(&d, &host, now);
                streams[g].restart(false);
                now += 0.05;
                let c = streams[g].tick(&host_changed, &host, &authored, now);
                apply(&mut worlds[g], &c);
                // Every guest's digests go on, every 3 s, ticks between them.
                for _ in 0..5 {
                    now += DIGEST_EVERY;
                    for h in 0..=g {
                        let d = digest(&worlds[h]);
                        streams[h].heard(&d, &host, now);
                        now += TICK;
                        let c = streams[h].tick(&[], &host, &authored, now);
                        apply(&mut worlds[h], &c);
                    }
                }
            }
            for (g, (s, w)) in streams.iter().zip(&worlds).enumerate() {
                assert_eq!(s.desyncs, 0, "{players} players: player {} out of step after its first digest", g + 2);
                let expected = if g == guests - 1 { 3 } else { 0 };
                assert_eq!(s.start_fixes, expected, "{players} players: player {}'s own save's books", g + 2);
                for (r, vals) in &host {
                    assert_eq!(repl::digest_of(&w[r]), repl::digest_of(vals), "{players} players: player {} holds {r} as the host", g + 2);
                }
            }
        }
    }

    #[test]
    fn a_guest_replaces_its_companion_roster_after_the_last_entry() {
        let mut roster = None;
        assert_eq!(receive_hit_companion(&mut roster, 0x1234, true), None, "a stream can restart mid-roster");
        assert_eq!(receive_hit_companion(&mut roster, 0, false), None);
        assert_eq!(receive_hit_companion(&mut roster, 0x1234, false), None);
        assert_eq!(receive_hit_companion(&mut roster, 0x1235, true), Some(BTreeSet::from([FormId(0x1234), FormId(0x1235)])));
        assert_eq!(receive_hit_companion(&mut roster, 0, true), Some(BTreeSet::new()), "all companions dismissed");
    }

    /// The host's destroyed references reach a guest once, and every one of them reaches
    /// a guest that joins (an empty shadow); one made whole goes as not destroyed.
    #[test]
    fn destroyed_references_reach_every_guest_once_and_a_late_one_whole() {
        let mut early = Shadow::default();
        let mut now: BTreeSet<u32> = [0x0013_3881].into_iter().collect();
        assert_eq!(destroyed_changes(&mut early, &now), vec![Change { reference: 0x0013_3881, value: Value::Destroyed(true) }]);
        assert!(destroyed_changes(&mut early, &now).is_empty(), "sent once");
        now.insert(0x0013_3899);
        assert_eq!(destroyed_changes(&mut early, &now), vec![Change { reference: 0x0013_3899, value: Value::Destroyed(true) }]);
        // A guest that joins now holds nothing yet: both go.
        let mut late = Shadow::default();
        let mut both: Vec<u32> = destroyed_changes(&mut late, &now).iter().map(|c| c.reference).collect();
        both.sort_unstable();
        assert_eq!(both, vec![0x0013_3881, 0x0013_3899]);
        // The host's game has one whole again.
        now.remove(&0x0013_3881);
        for shadow in [&mut early, &mut late] {
            assert_eq!(destroyed_changes(shadow, &now), vec![Change { reference: 0x0013_3881, value: Value::Destroyed(false) }]);
            assert!(destroyed_changes(shadow, &now).is_empty());
        }
        // Destroyed again: it goes again.
        now.insert(0x0013_3881);
        assert_eq!(destroyed_changes(&mut early, &now), vec![Change { reference: 0x0013_3881, value: Value::Destroyed(true) }]);
    }

    /// A guest tells the host its perks when they change, when the stream starts again
    /// and now and then; not on every tick.
    #[test]
    fn a_guest_tells_the_host_its_perks_when_they_change_and_now_and_then() {
        let mut sent = None;
        let perks = vec![0x000E_D568, 0x0001_5A2C];
        let first = perks_due(&mut sent, perks.iter().copied(), 1.0).expect("the first time");
        assert_eq!(repl::unpack_perks(&first), Some(perks.clone()));
        assert!(perks_due(&mut sent, perks.iter().copied(), 2.0).is_none(), "unchanged");
        assert!(perks_due(&mut sent, perks.iter().copied(), 1.0 + PERKS_EVERY - 0.1).is_none());
        assert!(perks_due(&mut sent, perks.iter().copied(), 1.0 + PERKS_EVERY).is_some(), "again, in case it was missed");
        let more = vec![0x000E_D568, 0x0001_5A2C, 0x0100_0801];
        assert_eq!(repl::unpack_perks(&perks_due(&mut sent, more.iter().copied(), 17.0).expect("changed")), Some(more));
        // The stream started again: nothing sent yet.
        sent = None;
        assert!(perks_due(&mut sent, std::iter::empty(), 18.0).is_some(), "a character with none says so");
    }

    /// A dead actor's inventory is this player's own loot: a `Value::Look` from the host
    /// keeps its base/level/rolls in `slow` but must not re-add or equip looted gear. A
    /// living actor's `Value::Look` still dresses it as the host's copy.
    #[test]
    fn a_hosts_look_does_not_redress_a_dead_actor() {
        use fnv_sim::forms::{ActorBase, ArmorClass, BaseData, BaseForm, Entry, Item, ItemKind};
        let (armor, npc_base, bare_base) = (FormId(0x0001_5001), FormId(0x0001_5002), FormId(0x0001_5003));
        let mut forms = fnv_sim::forms::FormStore::default();
        let armor_item = Item {
            kind: ItemKind::Armor, value: Some(50), money: None, auto_worth: None, weight: Some(5.0), slots: Some(1 << 2), projectile: None, health: Some(100), non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: Some(6.0), weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        for (id, sig, data) in [
            (armor, *b"ARMO", BaseData::Item(armor_item)),
            (npc_base, *b"NPC_", BaseData::Actor(ActorBase { entries: vec![Entry::new(armor, 1)], attributes: None })),
            (bare_base, *b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
        ] {
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(id, sig);
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut guest = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (corpse, alive) = (FormId(0xFF00_0001), FormId(0xFF00_0002));
        guest.world.place_as(corpse, npc_base, None, [0.0; 3], [0.0; 3]).unwrap();
        guest.world.place_as(alive, bare_base, None, [10.0, 0.0, 0.0], [0.0; 3]).unwrap();
        assert_eq!(guest.world.equipment(corpse), Some(vec![armor]), "starts wearing the armor");
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 1);

        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();

        // The actor is dead; this guest loots its armor.
        assert!(super::apply(&mut guest, &mut slow, &Change { reference: corpse.0, value: Value::Life { dead: true } }, None, &mut commands, false));
        assert_eq!(guest.world.remove_item(corpse, armor, 1).unwrap(), 1);
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 0);

        // The host's Look still lists the armor (on a rejoin, sweep, or resend): base/level/rolls
        // are recorded, but the corpse's inventory is untouched.
        let look = Change { reference: corpse.0, value: Value::Look { base: npc_base.0, level: 7, all_levels: true, rolls: 3, worn: vec![armor.0] } };
        assert!(!super::apply(&mut guest, &mut slow, &look, None, &mut commands, false));
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 0, "looted armor must not come back");
        let s = &slow[&corpse.0];
        assert_eq!((s.base, s.level, s.all_levels, s.rolls), (npc_base.0, 7, true, 3));

        // A living actor's Look still adds and equips the worn item.
        assert_eq!(guest.world.item_count(alive, armor).unwrap(), 0);
        let live_look = Change { reference: alive.0, value: Value::Look { base: bare_base.0, level: 5, all_levels: false, rolls: 1, worn: vec![armor.0] } };
        assert!(super::apply(&mut guest, &mut slow, &live_look, None, &mut commands, false));
        assert_eq!(guest.world.item_count(alive, armor).unwrap(), 1);
        assert_eq!(guest.world.equipment(alive), Some(vec![armor]));
    }
}
