//! Co-op, the game side of the network core (`nvf_coop`): hosting and joining a lobby from
//! the Co-op screens (`nvf_play::lobby`), this player's state sent to the others, the
//! other players drawn, and the host's world shared with its guests. `--host <port>` and
//! `--join <code>` do the same from the command line.
//!
//! **Shared progress** (`progress`, `story`; docs/design/coop-shared-progress.md): quest
//! rewards, stage offers, kill credit, saves and the host's quest, level and story go
//! between the games as `nvf_coop::progress` items on the reliable stream, checked on the
//! host by the rules it registers with its link (`host_progress_rules`) and its world (`host_forms`).
//!
//! **Off by default.** Nothing here opens a socket until the Co-op switch is on and a
//! lobby is created or joined [design]. Without a link every system here returns at once,
//! so single player is as it was; a run that never had a lobby does not even run most of
//! them ([`coop_runs`]).
//!
//! **The connection** ([`connect`]): the internet transport (`nvf_coop::stack`) under the
//! session, every packet sealed with Noise and each player known by its key. A host's
//! lobby gets an online code from the matchmaking service (else, LAN only or the service
//! unreachable, a code of its address, with the router asked to open the port); a guest
//! joins by either code or by an address. The host lets in a player joining by online
//! code when it is asked to (the Co-op Lobby), and can remove a guest (Kick), or keep it
//! out for the lobby's life (Ban). The host's checks of every guest message ([`HostForms`],
//! `nvf_coop::guard`) come first. The host's lobby list says how each guest is connected
//! and its ping (`Link::paths`). A load keeps the lobby ([`connect`]: the new run hosts it
//! again, with the same code).
//!
//! **The lobby browser** ([`browse`], docs/design/coop-lobby-browser.md): the host's lobby
//! may be public (listed, with a title, its place kept current) and may have a password; the
//! Join screen's Browse tab lists the public lobbies, keeps favourite hosts and reports a
//! lobby. Test aids for the online path in one game: [`test_service`].
//!
//! **The host's world.** The host runs the world: its NPCs are the only ones that think
//! (packages, fights, deaths). It sends each NPC it draws (where, facing, weapon out,
//! sneaking, aim, attacks, dead; [`share_npcs`]), and a guest's game turns its own NPCs'
//! AI off and draws them there ([`follow_npcs`], `Residents::remote`). A guest's hits on
//! NPCs are not applied in its game: they go to the host, which checks them against its
//! own world ([`checks`]) and applies them as that guest's actor's
//! (`nvf_play::combat::RemoteHit`), so the NPC reacts once, in the one world, and every
//! game sees it.
//!
//! **Split screen's lobby** (`crate::split`): a lobby for this PC only
//! ([`Coop::host_local`], beside the network lobbies of `connect`): a [`nvf_coop::seam::loopback::Udp`] on 127.0.0.1, no router
//! port and no firewall prompt, whose secret goes to player 2's game, which joins it
//! ([`Coop::start_joining`], from `--split-p2`'s session file) as a guest like any other:
//! the host's checks of every guest message apply to it unchanged. A load's restart that
//! had to take another port is followed ([`Coop::follow_host`]); it is not handed over as a
//! network lobby is ([`connect::hand_over`]: `split.rs` keeps its secret itself). A game
//! hosting a network lobby, or a guest of one, cannot add player 2 yet (docs/design/
//! coop-networking.md §17: the relay for a player 2 behind a guest is not ported).
//!
//! **The other players in the host's world.** On the host each guest is also an actor of
//! the world ([`stand_ins`]): a reference created from the player's record, its AI off,
//! that the network puts where the guest is (disabled while the guest is elsewhere, lost
//! or dead; deleted when it leaves, and never saved, `fnv_game::Game::coop_actors`). The
//! world's actors take it for the player (`Game::as_player`): they detect it, hear its
//! shots ([`PuppetShot`]), attack it whenever they would attack the player, and fight it
//! back when its hits (applied as that actor's) provoke them. Their hits on it do nothing
//! on the host: they go to its guest (`CombatStats::coop_hits`), whose game takes them on
//! its own player, with its own armour.
//!
//! **A guest's own game.** As a guest is welcomed, its own game is kept as it is then
//! (`nvf_play::save::KeepSolo`, `SoloBase`), and nothing of the host's world reaches it
//! (the host's NPCs and clock) until it is: each save it makes in the host's world is its
//! own game where it left it, with the character as it is now [design].
//!
//! **What a guest does.** It picks locks and hacks terminals, and so does the host: what
//! either unlocks is unlocked for everyone (`nvf_play::lockpick::LockOpened`), once the
//! host's checks find the lock there and the guest at it ([`checks::unlock`]).
//!
//! Every game sends its player's place, feet and heading over `nvf_coop::net` (the host
//! passes them between guests), and draws the other players as NPCs the network moves:
//! engine-only puppets with a reference no load order has ([`PUPPET_REF`]), so no script,
//! AI package or physics body ever sees or fights them (the same drawing as the
//! `--npc-travel` travellers, `nav::show_actor`).
//!
//! **The host's clock.** The host sends its game clock ([`net::ClockView`]); a guest sets
//! its own to it when they differ, so the time of day, and what NPCs do by it, is the
//! same in every game.
//!
//! **The host's world on a guest.** An NPC the host simulates where the guest is, the guest
//! draws there too: one the host's scripts enabled is enabled in the guest's world, and
//! one it moved is moved there ([`follow_npcs`]). An actor the host's scripts made (a
//! dynamic reference) is made in the guest's world under the host's number, of the host's
//! base, and every NPC's leveled picks are read at the host's level and rolls, so each
//! looks the same on every screen ([`follow_looks`]); the guest's own created references
//! are numbered above the host's ([`GUEST_CREATED`]). The host's world wins whatever the
//! guest's save did: an NPC dead in the guest's game but alive in the host's stands up
//! again ([`place_like_host`]), and an actor the guest's game draws near the host that the
//! host's world does not have is disabled for as long as the guest is in the host's world
//! ([`not_in_hosts_world`]). What the host's scripts enabled or disabled that is not an
//! NPC it draws goes as its world's presence: every placed reference whose own enabled
//! flag differs from its plugin's ([`presence_of`], `net::Msg::Presence`); a guest takes
//! those flags, and once it has the whole list puts back its plugin's flag on what only
//! its own game changed ([`follow_presence`]). Doors go the same way ([`share_doors`]):
//! one a player opens or closes goes to everyone at once (`net::Msg::Door`), and the
//! host's doors whose open flag differs from their plugin's go as a list, for a guest who
//! joins or arrives later. The host's script scenes go too ([`scene`]): a guest is held
//! as the host's scripts hold the host, sees the same fades and is brought beside the
//! host. None of it reaches the guest's own saves.
//!
//! **What the host's NPCs say.** The lines the host's NPCs are saying (`Game::speech`),
//! and the NPC's lines of the host's own conversation ([`conversation_line`]), go to the
//! guests ([`net::LineView`]), whose games say them as the host's does, voice and
//! subtitles, timed by the host and without their scripts (`Game::set_remote_speech`).
//!
//! **What they do.** Each state carries the weapon in hand, whether it is out, aimed or
//! down the sights, sneaking, in the air, what is worn, and counters of the attacks and
//! reloads begun: the puppet draws and holsters, crouches, aims (as a fighter does,
//! `npc_combat::Fighters::set_puppet`) and plays one attack or reload for each the counter
//! went up, so a lost packet loses none. A shot is heard where it is fired (the gun's
//! sound, near or distant, as an NPC's: [`shot_sound`]). A puppet's head is left to its
//! animation: it does not turn to look at the player.
//!
//! **How they look.** Each game sends its player's look from the character creator
//! (race, sex, hair, eyes, face; [`encode_look`]); the others draw that player from the
//! player's own record with it (`ActorWorld::looks`), as this game draws its own body.
//!
//! **Down, not dead.** A player whose health runs out in co-op is down ([`downed`]): the
//! body drops as a ragdoll (here and on the others' screens) and the view stays with it,
//! without the death camera's slow motion (`death_cam::DeathCam::downed_in_coop`) but
//! fading to black, where the downed screen says how to respawn or that someone revives
//! (`nvf_play::coop_downed`). Another player who aims at the body where it lies on their
//! screen gets "Revive" over the name (`nvf_play::coop_mates`), and pressing Activate
//! revives them with a Stimpak of their own: the downed player, healed
//! (`Game::resurrect`), gets up from where the body lies, the camera following the body
//! (`player_knockdown.rs`); on the others' screens its puppet plays the get-up clip from
//! its own ragdoll's pose ([`revive`]). After the host's lobby row "Respawn wait" (60 seconds
//! by default, [`RESPAWN_AFTER`]; 0 is no wait) a downed player (the host
//! too, alone in the lobby or not) can press Activate to stand up again beside another
//! player up, else where it lies.
//!
//! **Dropouts.** A player whose link goes quiet stays where it was last seen, frozen,
//! while the link reconnects; only a player who quit or stayed away past the grace is
//! removed.
//!
//! Log: `co-op: hosting on UDP port <p> ...`, `co-op: lobby code <code> ...` and the rest of
//! [`connect`]'s, `co-op: welcomed as player <n>`, `co-op: <name> joined`, `co-op:
//! player <n> left`, `co-op: player <n> at <place> feet (x, y, z) yaw <deg>` (the first
//! state from each player, then one every [`STATE_LOG_EVERY`] seconds), `co-op: not
//! joined: <why>` (what the join screen says), `co-op: turned away <n> Hello(s) without
//! the lobby's secret` (the host, at most once a second), `co-op check: <reason>` (a
//! guest's message the host refused).

use crate::actors::ActorWorld;
use crate::attack_anims::{AttackTimes, Move, PlayAttack};
use crate::locomotion::{Dying, Locomotion};
use crate::nav::{show_actor, Who};
use crate::npc_combat::{Fighters, PuppetPose};
use crate::outfits::{Equipment, PuppetEquipment};
use crate::residents::{RemotePose, Residents};
use crate::weapons::WeaponHold;
use crate::world::{Streamer, WorldData, WorldRoot};
use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use fnv_actor::weapon::AnimType;
use fnv_game::chargen::Look;
use fnv_sim::FormId;
use nvf_assets::actor::ActorParts;
use nvf_assets::model::ModelCtx;
use nvf_coop::guard::FormCheck;
use nvf_coop::net::{self, attack, flag, hit_flag, npc_block, npc_flag, Event, HitAt, HitView, LimbView, Link, NpcState, Place, PlayerState, Session};
use nvf_coop::seam::{loopback, SharedSecret, Transport};
use nvf_play::combat::{ActorHit, CombatStats, HitMore, RelayedHit, RemoteHit};
use nvf_play::coop_mates::{Mate, SocialMates};
use nvf_play::loading::{Loading, TravelRequest};
use nvf_play::lobby::{Browse, CoopSwitch, HostOptions, Hosting, Joining, LobbyRequest, LobbyState};
use nvf_play::lockpick::{LockOpened, OpenedBy};
use nvf_play::player::Player;
use nvf_play::sfx::{Ear, PlaySound, SecondListener, Sfx};
use nvf_play::{Location, PlayState, RefVisual, Travel};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

mod acts;
mod browse;
mod connect;
mod edition;
mod error_dialog;
mod games;
mod loot;
pub(crate) mod net_settings;
mod test_service;
mod areas;
mod arm;
mod drink;
pub(crate) mod checks;
mod codemod_sync;
mod far_combat;
pub(crate) mod leave;
mod places;
mod progress;
mod rejoin;
mod replication;
mod revive;
mod scene;
mod social;
mod story;
mod syncing;
mod tables;
mod matches;
pub(crate) mod voice;
mod traps;

pub use connect::set_load_order;
pub use edition::LoadOrderEntry;
pub use leave::HoldLeave;

/// How far behind the newest state the others are drawn, so there are two to blend.
const DELAY: f32 = 0.1;
/// After a leash trip, the next waits this long (the trip's loading screen comes first).
const LEASH_EVERY: f32 = 5.0;
/// The puppets' references: plugin index FE, which no FNV load order uses.
const PUPPET_REF: u32 = nvf_play::coop_downed::PUPPET_BASE;
/// The record a player is drawn from: the player's own, as this game draws its own body
/// (`player_body.rs`).
const PLAYER_BASE: u32 = FormId::PLAYER_BASE.0;
/// A guest takes the host's NPCs as being where it is only this long after the host
/// came there (seconds): before, they may be the place it left.
const HOST_SETTLE: f32 = 1.0;
/// Where a shot is heard from, above the shooter's feet (about the gun's height).
const GUN_HEIGHT: f32 = 100.0;
/// A guest takes the host's clock when they differ by more than this (game hours: three
/// game minutes, six real seconds at TimeScale 30) [design].
const CLOCK_SLACK: f32 = 0.05;
/// A downed player can respawn after this long (seconds) [design]: the default of the host's lobby
/// row `respawn-wait` (0 to 120), which a game with no lobby settings falls back to.
const RESPAWN_AFTER: f32 = 60.0;
/// Env var (a test aid): `1` starts a session with Friendly Fire on.
pub const FRIENDLY_FIRE_ENV: &str = "NVF_COOP_FRIENDLY_FIRE";
/// Another player up within this distance (same place) can come and revive a downed one
/// [design].
const ALONE_NEAR: f32 = 8192.0;
/// How long a knocked-down body is left to get up once its player's does (seconds): the
/// get-up clip is about 2 s, and the ragdoll may take a moment to start it [design].
const KNOCK_GETUP_SECS: f32 = 6.0;
/// A puppet holds its aim this long after an attack, aimed or not (seconds).
const AIM_AFTER_ATTACK: f32 = 1.5;
/// [design] Seconds to keep a player's puppet raised for a reload clip, which lasts a few seconds.
const RELOAD_HOLD: f32 = 3.0;
/// Env var: a guest's game a load restarts goes to its host again (`rejoin`).
pub const REJOIN_ENV: &str = "NVF_COOP_REJOIN_HOST";
/// Env var: a guest's game a load restarts shows the syncing screen until the host's
/// world is in (`syncing`).
pub const SYNC_ENV: &str = "NVF_COOP_SYNC_SCREEN";
/// Env vars: the lobby a guest's run that a load started joins, and its password
/// ([`carry_join`]): a join from the main menu, or a guest's load while joined.
pub const JOIN_ENV: &str = "NVF_COOP_JOIN";
pub const JOIN_PASSWORD_ENV: &str = "NVF_COOP_JOIN_PASSWORD";
/// Env var: where a guest's run that a load started finds the host the run before it was
/// with (`nvf_coop::stack::Resume::to_text`): it goes straight back there before it asks
/// by the lobby's code again ([`carry_join`], [`GoBack`]).
pub const RESUME_ENV: &str = "NVF_COOP_RESUME";
/// A guest's run that a load started asks at the host's address for this long (seconds)
/// before it joins by the lobby's code again [design: a host that is there answers within
/// a second; an address that no longer leads to it (a router that forgot the path) never
/// does, and the join by code then takes its usual time].
const GO_BACK_FOR: f32 = 5.0;

/// What a guest's run that a load started does about the host it asked at its address:
/// `found` is whether the host welcomed it, `waited` how long it has asked (seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GoBack {
    Wait,
    /// Welcomed: with the host again, the matchmaking service not asked.
    Back,
    /// No answer for [`GO_BACK_FOR`]: join by the lobby's code, as a new guest does.
    ByCode,
}

fn going_back_step(found: bool, waited: f32) -> GoBack {
    if found {
        GoBack::Back
    } else if waited >= GO_BACK_FOR {
        GoBack::ByCode
    } else {
        GoBack::Wait
    }
}

/// A load restarts the game (`crate::handoff`), and a guest's link does not go across:
/// the lobby's code and password go in the environment the new run starts with, which
/// joins it as it starts ([`carried_join`]), behind the syncing screen [design: a join
/// from the main menu has no world of its own to play in until a save is loaded; #5019].
fn carry_join(code: &str, password: &str) {
    std::env::set_var(JOIN_ENV, code);
    std::env::set_var(JOIN_PASSWORD_ENV, password);
    std::env::set_var(SYNC_ENV, "1");
}

/// The way straight back to the host goes to the run a load starts (None: there is none,
/// and that run joins by the code alone).
fn carry_resume(resume: Option<nvf_coop::stack::Resume>) {
    match resume {
        Some(r) => std::env::set_var(RESUME_ENV, r.to_text()),
        None => std::env::remove_var(RESUME_ENV),
    }
}

/// The way back a load carried to this run ([`carry_resume`]), taken out of the
/// environment.
fn carried_resume() -> Option<nvf_coop::stack::Resume> {
    let text = std::env::var(RESUME_ENV).ok();
    std::env::remove_var(RESUME_ENV);
    nvf_coop::stack::Resume::parse(&text?)
}

/// The way back a guest's load hands to the next run (pure): the link's own, and before
/// the host answered, the one this run was started with for the same lobby. Once welcomed
/// without one (the path goes through another player or a relay), none.
fn resume_to_carry(
    own: Option<nvf_coop::stack::Resume>,
    welcomed: bool,
    code: &str,
    carried: Option<&(String, nvf_coop::stack::Resume)>,
) -> Option<nvf_coop::stack::Resume> {
    own.or_else(|| carried.filter(|(c, _)| !welcomed && c == code).map(|(_, r)| *r))
}

/// A guest's load: the new run joins the same lobby (the link is let go without a
/// goodbye, as a host's is, so the host keeps its place a while). This run stops looking
/// for the host: a second link from it would take the new run's place.
fn hand_over_join(coop: &mut Coop) {
    let Some(code) = coop.joined_code.clone() else { return };
    let welcomed = coop.joining == Joining::Found || coop.link.as_ref().is_some_and(|l| l.id().is_some());
    let own = coop.control.as_ref().and_then(nvf_coop::stack::Control::resume);
    let resume = resume_to_carry(own, welcomed, &code, coop.carried.as_ref());
    match &resume {
        Some(r) => info!("co-op: a load restarts the game: the new run goes straight back to the host at {} (or joins {code} again)", r.host),
        None => info!("co-op: a load restarts the game: the new run joins {code} again"),
    }
    carry_join(&code, &coop.join_password);
    carry_resume(resume);
    if let Some(link) = coop.link.take() {
        link.abandon();
    }
    coop.control = None;
    coop.going_back = None;
    if coop.joining == Joining::Finding {
        coop.joining = Joining::Idle;
        coop.finding_since = None;
    }
    coop.handed_off = true;
}

/// What a join from the main menu does this frame (pure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuJoin {
    /// No such join, or the host has not answered yet.
    Wait,
    /// The host welcomed this game: its save loads now.
    Load,
    /// The join failed or was called off: no save loads, the Join screen says why.
    Forget,
}

/// A join from the main menu (`pending`): its save loads only once the host welcomed it.
fn menu_join_step(pending: bool, joining: &Joining) -> MenuJoin {
    match (pending, joining) {
        (false, _) | (true, Joining::Finding) => MenuJoin::Wait,
        (true, Joining::Found) => MenuJoin::Load,
        (true, Joining::Idle | Joining::Failed(_)) => MenuJoin::Forget,
    }
}

/// The join a load carried to this run ([`carry_join`]), taken out of the environment so
/// a later run does not join again by itself: the code, and the password.
fn carried_join() -> Option<(String, String)> {
    let code = std::env::var(JOIN_ENV).ok().filter(|c| !c.trim().is_empty());
    let password = std::env::var(JOIN_PASSWORD_ENV).unwrap_or_default();
    std::env::remove_var(JOIN_ENV);
    std::env::remove_var(JOIN_PASSWORD_ENV);
    code.map(|c| (c, password))
}

/// The port a lobby opens on, UDP [design] (`nvf_coop::code::DEFAULT_PORT`).
const DEFAULT_PORT: u16 = nvf_coop::code::DEFAULT_PORT;
/// A guest looking for its host gives up after this long without an answer (seconds).
const FIND_FOR: f32 = 15.0;
/// Another player's state is logged when first heard, then once this often (seconds).
const STATE_LOG_EVERY: f32 = 10.0;
/// The host looks at the turned-away Hellos this often (seconds).
const DROPS_EVERY: f32 = 1.0;

/// What a lobby is asked for at start (the internet transport on top adds the command-line flags).
#[derive(Clone)]
pub struct Config {
    /// Host on this UDP port.
    pub host: Option<u16>,
    /// Join the lobby this code names.
    pub join: Option<String>,
    /// The name the other players see.
    pub name: String,
}

pub struct CoopPlugin(pub Config);

#[derive(Resource)]
pub(crate) struct Coop {
    /// None while no lobby is open or joined.
    link: Option<Link>,
    /// Voice frames taken from other players, waiting for `voice::pump`.
    voice_heard: Vec<nvf_coop::voice::VoiceFrame>,
    /// A lobby was opened or a join begun in this run (every place that sets [`Coop::link`]
    /// sets this too), and it stays set after the lobby ends: the systems that clean up
    /// after a session keep running ([`coop_runs`]).
    session_seen: bool,
    /// Item uses taken from other players on the optional lane, waiting for `peer_uses`.
    uses_heard: Vec<nvf_coop::item_use::ItemUse>,
    /// The loopback port and secret of the lobby this game opened for split screen's player 2
    /// ([`Coop::host_local`]).
    local: Option<(u16, u64)>,
    name: String,
    peers: BTreeMap<u8, Peer>,
    /// The host's newest state (guests only).
    host: Option<PlayerState>,
    host_lost: bool,
    /// A guest's: the host said its game starts again to load a save, and its new run has
    /// not welcomed this guest back yet ([`Coop::host_event`], #5908).
    host_restarting: bool,
    /// A guest's: welcomed back by the host's new run after its load: taken beside the host
    /// once more (`rejoin`), wherever the save put it.
    trip_again: bool,
    /// When the last leash trip was asked for (seconds of `Time`).
    last_leash: Option<f32>,
    /// The host's code, once hosting.
    code: Option<String>,
    note: Option<String>,
    /// The transport's control ([`connect`]): the service's events, join answers.
    control: Option<nvf_coop::stack::Control>,
    /// The host's port, and whether its router opened it for an address code.
    port: u16,
    opened: bool,
    /// The router's answer on the way (an address code), and an online code asked for.
    reaching: Option<std::sync::Mutex<std::sync::mpsc::Receiver<nvf_coop::reach::Reach>>>,
    online_pending: bool,
    /// The host's: players joining by online code waiting for its answer (their number in
    /// the service's lobby, name).
    asking: Vec<(u32, String)>,
    /// A guest's: the host was asked to let it in, and has not answered.
    awaiting_host: bool,
    /// The host's online lobby's secret (it takes the code back after a load's restart),
    /// and whether this run handed the lobby to the run a load starts ([`connect::hand_over`]).
    secret: Option<String>,
    handed_off: bool,
    /// A lobby for this PC only (split screen's) whose run a load is restarting: its link
    /// ends without a goodbye ([`hand_over_on_load`]).
    quiet_on_load: bool,
    /// The lobby browser ([`browse`]): the host's choices, the password typed to join, the
    /// Browse tab's request, its list and when it last asked, a report on its way (and its
    /// code) and the last one's answer, the favourite hosts, the host's place for its
    /// listing (and when it was looked up) and the listing last sent.
    host_options: HostOptions,
    join_password: String,
    /// The code this guest joined (not split screen's loopback lobby): carried to the run
    /// a load starts ([`carry_join`]).
    joined_code: Option<String>,
    /// A guest's run that a load started is asking at its host's address ([`GoBack`]):
    /// the lobby's code to join by when nothing answers, and the address.
    going_back: Option<(String, std::net::SocketAddr)>,
    /// The way back a load carried to this run, with its lobby's code: it goes on to the
    /// next run when this one loads again before the host answered ([`resume_to_carry`]).
    carried: Option<(String, nvf_coop::stack::Resume)>,
    browse_job: Option<browse::BrowseJob>,
    browse: Browse,
    browse_at: f32,
    report_job: Option<browse::ReportJob>,
    report_code: String,
    report_note: Option<(String, String)>,
    favourites: Vec<String>,
    place: String,
    place_at: f32,
    listing_sent: Option<(bool, String, String, bool)>,
    joining: Joining,
    /// A failed join's reason not yet shown in the world ([`Coop::fail`],
    /// [`tell_failed_join`]).
    untold_failure: Option<String>,
    /// Structured join failure awaiting the in-game modal popup ([`error_dialog`]).
    pending_error_popup: Option<nvf_coop::join_error::JoinError>,
    finding_since: Option<f32>,
    join_lan_port: Option<u16>,
    /// A join from the main menu: the save that loads once the host welcomes this game,
    /// and the lobby's code and password the load carries ([`menu_join_step`]).
    load_on_welcome: Option<(std::path::PathBuf, String, String)>,
    /// The host's checks were given the load order and the world's rules.
    forms_set: bool,
    /// The host's checks on shared progress are on its link ([`host_progress_rules`]).
    rules_set: bool,
    /// When each player's state was last logged.
    state_logged: BTreeMap<u8, f32>,
    /// The host's Hellos turned away for the secret, as of the last look, and when.
    hello_drops: (u64, f32),
    /// A guest's: the host's NPCs as heard, by reference.
    npcs: HashMap<u32, NpcTrack>,
    /// A host's: the attacks and reloads each of its NPCs began, counted.
    npc_attacks: HashMap<u32, acts::NpcActs>,
    /// A guest's: which of the host's NPCs swim or are in the air ([`acts`]).
    npc_moves: HashMap<u32, acts::CopyMoves>,
    /// A guest's: whether each of the host's NPCs it told of limps, and when it was told.
    npc_limps: HashMap<u32, (bool, f32)>,
    /// A guest's: hit reactions told and not played yet, with their hit location and when
    /// they were heard (seconds of `Time`).
    reactions: Vec<(nvf_coop::acts::Who, u8, f32)>,
    /// A host's: what its NPCs were asked to play last frame, told this frame ([`acts`]).
    npc_begun: Vec<PlayAttack>,
    /// A host's: which clip in turn those began with ([`AttackTimes::begun`]), once known.
    npc_turns: Vec<(PlayAttack, u8)>,
    /// A guest following the host's world: whether this game's actors' AI was off before.
    ai_was_off: Option<bool>,
    /// A joining guest: its own world logic is held until it is flagged a guest
    /// ([`hold_joining_world`]).
    joining_held: bool,
    /// A guest's: when (seconds of play) the host's clock was last heard, for
    /// [`guest_hours_passed`].
    clock_heard: Option<f32>,
    /// A guest's: the host's place, and since when it has been there (seconds of `Time`).
    host_place: Option<(Place, f32)>,
    /// A guest's: welcomed by this host and not yet taken beside it (`rejoin`); the
    /// syncing screen holds its ask meanwhile (`syncing`).
    join_trip: bool,
    /// This player is down: since when (seconds of `Time`), and whether it was told it
    /// can respawn.
    downed_at: Option<f32>,
    told_respawn: bool,
    /// Down with no other player up near ([`ALONE_NEAR`]).
    alone_down: bool,
    /// The lobby's Friendly Fire rule: set by the host, sent to the guests
    /// (`replication`); off, players' hits on each other (and their companions') are
    /// dropped by the host.
    pub(crate) friendly_fire: bool,
    /// The host's "Shared faction standing" row (`games::sync_lobby_settings`): its world
    /// judges each guest through its own disguises and its guests show its reputations
    /// (`fnv_game::coop_standing`).
    pub(crate) shared_standing: bool,
    /// The host's "Extra co-op games" row, to send the guests (`games`, `replication`).
    pub(crate) extra_games: bool,
    /// What a guest heard the host choose for the extra games.
    pub(crate) host_extra: Option<bool>,
    /// The host's lobby settings as a host sends them (every row by key,
    /// `nvf_play::lobby_settings`), and what a guest heard the host's to be.
    pub(crate) lobby_rows: Vec<(String, String)>,
    pub(crate) host_lobby: Option<Vec<(String, String)>>,
    /// The downed player this one was last told it can revive.
    revive_offer: Option<u8>,
    /// This player's revive waiting for the downed player's game to answer ([`revive`]).
    reviving: revive::Reviving,
    /// Revived by this player (name), shown on the black until it lifts.
    revived_by: Option<String>,
    /// References whose every body in the world is taken away on the next frame ([`draw`]:
    /// players who left), and when the bodies were last checked for strays.
    strays: Vec<u32>,
    /// References of players who left while knocked down: their knock-out is cleared.
    unknock: Vec<u32>,
    swept_at: f32,
    /// A guest's: its own actors near the host that the host's world does not have, since
    /// when each has not been heard of, and those it disabled ([`not_in_hosts_world`]).
    unheard: HashMap<u32, f32>,
    hidden: HashSet<FormId>,
    /// A guest's: references the host's scripts disabled (and have not enabled since)
    /// ([`place_like_host`]).
    host_disabled: HashSet<u32>,
    /// A guest's: the host's world's presence as heard ([`follow_presence`]), and the
    /// enabled flags it changed in this world, as they were (put back on leaving).
    presence: HostPresence,
    presence_was: HashMap<FormId, bool>,
    /// A host's: its world's presence serial when the list was last made, and when.
    presence_made: Option<(u64, f32)>,
    /// Doors ([`share_doors`]): each door's open flag as last seen here, the doors this
    /// player used lately (and when), the doors others opened or closed (who, the door,
    /// open) not yet applied; a guest's: the host's doors' list as heard and the flags it
    /// changed here, as they were; a host's: when its list was last made.
    doors_seen: HashMap<u32, bool>,
    door_used: HashMap<u32, f32>,
    doors_in: Vec<(u8, u32, bool)>,
    doors_heard: HostPresence,
    doors_was: HashMap<FormId, bool>,
    doors_made: Option<f32>,
    /// A guest's: the host's level, all-levels flag and rolls taken for each NPC
    /// ([`follow_looks`]), and whether its own created references are numbered from
    /// [`GUEST_CREATED`] yet.
    looks_taken: HashMap<u32, (u16, bool, u8)>,
    numbered: bool,
    /// A guest: what the host's game draws each of its NPCs wearing and holding
    /// (`net::Msg::Wear`), and what this game last dressed each in ([`follow_looks`]).
    wear_heard: HashMap<u32, Vec<u32>>,
    wear_taken: HashMap<u32, Vec<u32>>,
    /// A guest's: the lines the host's NPCs are saying, and when they came.
    host_lines: Option<(f32, Vec<net::LineView>)>,
    /// Replication (`replication`), and its newest perf line for the corner readout.
    repl: replication::Repl,
    areas: areas::Areas,
    /// The host's fights of its undrawn actors with guests away from it.
    far: far_combat::FarFights,
    /// The host's: the NPCs it sent last round, and since when each has not been drawn
    /// ([`share_npcs`]: sent on a while from where its AI has it).
    sent_npcs: HashMap<u32, Option<f32>>,
    repl_hud: Option<String>,
    /// A guest's: the host ended the lobby (told, or gone too long), not yet acted on
    /// ([`leave::guest_leaves`]).
    ended: bool,
    /// A guest's way out while it autosaves ([`leave`]).
    leaving: leave::Leaving,
    /// A guest's way out is done (autosaved, the link stopped) and the main menu is on its
    /// way: this game still stands in the host's world until then ([`follow_npcs`]).
    parting: bool,
    /// The host's script scenes ([`scene::share_scene`]).
    scene: scene::Shared,
    /// The host's checks of what guests send against its world ([`checks`]): what each
    /// refused, counted, and the guests' drops and forced resends it keeps count of.
    checks: checks::HostChecks,
    /// The players' actions heard on the reliable stream, by sender (`social`).
    actions_in: Vec<(u8, Vec<u8>)>,
    /// The duels and trades the host's checks know of (`social::Open`).
    social_open: social::Open,
    /// Shared progress's state on this side (`progress`).
    progress: progress::Shared,
    /// The host's story for the guests (`story`).
    story: story::Shared,
    /// Code Mods 0.3 Pillar 1 (`coop-net`) sync state (`codemod_sync`).
    codemod: codemod_sync::CodemodSync,
}

impl Coop {
    fn new(name: String) -> Coop {
        Coop {
            link: None,
            voice_heard: Vec::new(),
            session_seen: false,
            uses_heard: Vec::new(),
            local: None,
            name,
            peers: BTreeMap::new(),
            host: None,
            host_lost: false,
            host_restarting: false,
            trip_again: false,
            last_leash: None,
            code: None,
            note: None,
            control: None,
            port: DEFAULT_PORT,
            opened: false,
            reaching: None,
            online_pending: false,
            asking: Vec::new(),
            awaiting_host: false,
            secret: None,
            handed_off: false,
            quiet_on_load: false,
            host_options: HostOptions::default(),
            join_password: String::new(),
            joined_code: None,
            going_back: None,
            carried: None,
            browse_job: None,
            browse: Browse::Idle,
            browse_at: f32::NEG_INFINITY,
            report_job: None,
            report_code: String::new(),
            report_note: None,
            favourites: Vec::new(),
            place: String::new(),
            place_at: f32::NEG_INFINITY,
            listing_sent: None,
            joining: Joining::Idle,
            untold_failure: None,
            pending_error_popup: None,
            finding_since: None,
            join_lan_port: None,
            load_on_welcome: None,
            forms_set: false,
            rules_set: false,
            state_logged: BTreeMap::new(),
            hello_drops: (0, 0.0),
            npcs: HashMap::new(),
            npc_attacks: HashMap::new(),
            npc_moves: HashMap::new(),
            npc_limps: HashMap::new(),
            reactions: Vec::new(),
            npc_begun: Vec::new(),
            npc_turns: Vec::new(),
            ai_was_off: None,
            joining_held: false,
            clock_heard: None,
            host_place: None,
            join_trip: false,
            downed_at: None,
            told_respawn: false,
            alone_down: false,
            friendly_fire: std::env::var(FRIENDLY_FIRE_ENV).is_ok_and(|v| v == "1"),
            shared_standing: false,
            extra_games: false,
            host_extra: None,
            lobby_rows: Vec::new(),
            host_lobby: None,
            revive_offer: None,
            reviving: revive::Reviving::default(),
            revived_by: None,
            strays: Vec::new(),
            unknock: Vec::new(),
            swept_at: 0.0,
            unheard: HashMap::new(),
            hidden: HashSet::new(),
            host_disabled: HashSet::new(),
            presence: HostPresence::default(),
            presence_was: HashMap::new(),
            presence_made: None,
            doors_seen: HashMap::new(),
            door_used: HashMap::new(),
            doors_in: Vec::new(),
            doors_heard: HostPresence::default(),
            doors_was: HashMap::new(),
            doors_made: None,
            looks_taken: HashMap::new(),
            numbered: false,
            wear_heard: HashMap::new(),
            wear_taken: HashMap::new(),
            host_lines: None,
            repl: Default::default(),
            areas: Default::default(),
            far: Default::default(),
            sent_npcs: HashMap::new(),
            repl_hud: None,
            ended: false,
            leaving: Default::default(),
            parting: false,
            scene: Default::default(),
            checks: Default::default(),
            actions_in: Vec::new(),
            social_open: social::Open::default(),
            progress: Default::default(),
            story: Default::default(),
            codemod: Default::default(),
        }
    }
}

/// Whether the co-op systems have anything to do (pure, for the tests): a lobby is open,
/// joined or being joined now (`linked`), one was in this run (`seen`: what a session
/// leaves behind, puppets, the guest's world logic, hidden references, is cleaned up by
/// the same systems after it ends), or the replication perf readout's test aid is on
/// (`solo_perf`: it measures a game alone too). Otherwise the game is single player and
/// has never been anything else in this run, and every system this gates would return at
/// once.
fn runs_coop(linked: bool, seen: bool, solo_perf: bool) -> bool {
    linked || seen || solo_perf
}

impl Coop {
    /// [`runs_coop`] for this game.
    fn runs(&self) -> bool {
        runs_coop(self.link.is_some(), self.session_seen, replication::solo_perf())
    }
}

/// The run condition of the co-op systems that have nothing to do in single player
/// ([`runs_coop`]): a single player game dispatches only the few left without it (the
/// lobby screens' asks, the shared world's pause, the settings the next lobby opens with,
/// the environment a load carried, shared progress's mailbox), so a game with co-op idle
/// costs next to nothing a frame. Read before every gated group each frame, so a lobby
/// opened by [`lobby`] earlier in the frame runs the systems after it in that same frame.
fn coop_runs(coop: Res<Coop>) -> bool {
    coop.runs()
}

impl Plugin for CoopPlugin {
    fn build(&self, app: &mut App) {
        net_settings::register(app);
        let c = &self.0;
        let mut coop = Coop::new(c.name.clone());
        coop.favourites = browse::load_favourites();
        // A lobby a load restarted, or a scripted run's, takes its choices from the
        // environment (the lobby screen sets them otherwise).
        coop.host_options = connect::options_from_env();
        coop.join_password = coop.host_options.password.clone();
        // The main menu's run after a lobby ended neither hosts nor joins, whatever the
        // command line it was started with says (`leave`).
        let ended = std::env::var_os(leave::NO_LOBBY_ENV).is_some();
        std::env::remove_var(leave::NO_LOBBY_ENV);
        let join = carried_join();
        let resume = carried_resume();
        if ended {
            info!("co-op: the lobby ended in the run before: not hosting or joining");
        } else if let Some(port) = c.host {
            coop.start_hosting(port, None);
        } else if let Some((port, again)) = connect::handed_over() {
            info!("co-op: hosting the lobby on UDP port {port} again (a load restarted the game, or {} is set)", connect::HOST_ENV);
            coop.start_hosting(port, again);
            coop.not_hosted_again();
        } else if let Some(join) = c.join.as_deref() {
            coop.start_joining(join);
        } else if let Some((code, password)) = join {
            coop.join_password = password;
            match resume {
                Some(r) => coop.start_going_back(&code, &r),
                None => {
                    info!("co-op: joining {code} again (a load restarted the game)");
                    coop.start_joining(&code);
                }
            }
        }
        // The command line's lobby turns the switch on for this run (not kept).
        let on = coop.link.is_some();
        app.insert_resource(coop)
            .init_resource::<HoldLeave>()
            .add_message::<PuppetShot>()
            .add_message::<nvf_play::coop_voice::VoiceOut>()
            .add_message::<nvf_play::coop_voice::VoiceIn>()
            .add_plugins(nvf_play::coop_progress::CoopProgressPlugin)
            .add_systems(
                PostStartup,
                (move |mut s: ResMut<CoopSwitch>| {
                    if on && !s.on {
                        s.on = true;
                    }
                })
                .after(nvf_play::lobby::load_switch),
            )
            // The same order as one chain; what has nothing to do in single player runs only
            // with [`coop_runs`]. The systems a single player game still runs say why.
            .add_systems(
                Update,
                (
                    (host_progress_rules, host_forms, replication::frame_clock, connect::poll).chain().run_if(coop_runs),
                    // The lobby screens' asks (a lobby opened or joined from the menus, the
                    // Browse tab, a join from the main menu) and the page they show: always.
                    lobby,
                    (
                        send,
                        // Its `LockOpened` reader, skipped in single player, may read the
                        // last frame's unlocks on the frame a lobby opens: a host has no
                        // guest to tell yet, and the host checks a guest's at the lock
                        // (`checks::unlock`), so nothing comes of them. `share_npcs`,
                        // `share_doors` and the replication readers likewise.
                        take_events,
                        (social::pump, voice::pump, matches::near, matches::mirror_extra).chain(),
                        share_doors,
                        social_mates,
                        areas::coop_areas,
                        share_npcs,
                        replication::replicate,
                        follow_looks,
                        follow_npcs,
                    )
                        .chain()
                        .run_if(coop_runs),
                    (
                        leash.run_if(coop_runs),
                        // Always: each reads its environment variable once and takes it out
                        // of the environment, which a load's new run would inherit otherwise.
                        rejoin::rejoin_host,
                        syncing::syncing,
                        games::sync_extra_games.run_if(coop_runs),
                        // Always: the settings page's friendly fire and join approval rows
                        // are what the next lobby opens with (`Coop::start_hosting`).
                        games::sync_lobby_settings,
                    )
                        .chain(),
                    (scene::share_scene, downed, revive::bodies, replication::hud).chain().run_if(coop_runs),
                )
                    .chain()
                    .after(nvf_play::PlaySet::Physics),
            )
            .add_systems(Update, hold_joining_world.before(nvf_play::PlaySet::Scripts).run_if(coop_runs))
            .add_systems(Update, test_service::test_pickup.run_if(test_service::pickup_wanted))
            // Always: this player's own menus pause the world in single player too
            // (`nvf_play::coop_hold`).
            .add_systems(Update, hold_from_peers.before(nvf_play::PlaySet::Input))
            .add_systems(Update, (track_place, hand_over_on_load.after(leave::guest_leaves).before(crate::handoff::leave)).run_if(coop_runs))
            // Always: a join that failed is told on the screen it was asked from.
            .add_systems(Update, tell_failed_join.after(connect::poll).after(take_events))
            // Always: outside a lobby it discards this player's queued item uses, so a lobby
            // opened later does not send the single player game's ones.
            .add_systems(Update, send_uses.after(voice::pump).before(matches::near))
            // Like send_uses, consume pickup notices outside a lobby too, so the first
            // shared frame cannot claim an item picked up in single player.
            .add_systems(Update, loot::tick.after(replication::replicate).before(follow_looks))
            .add_systems(Update, traps::traps.after(replication::replicate).run_if(coop_runs))
            .add_systems(Update, (replication::dismember_out.before(replication::replicate), replication::dismember_in.after(replication::replicate)).run_if(coop_runs))
            .add_systems(Update, (acts::reactions_out.before(replication::replicate).after(share_npcs), acts::reactions_in.after(replication::replicate), acts::remote_limps.after(take_events)).run_if(coop_runs))
            .add_systems(Update, (replication::blasts_out.before(replication::replicate), replication::blasts_in.after(replication::replicate)).run_if(coop_runs))
            .add_systems(Update, (replication::shots_out.before(replication::replicate), replication::shots_in.after(replication::replicate)).run_if(coop_runs))
            .add_systems(Update, (replication::impacts_out.before(replication::replicate), replication::impacts_in.after(replication::replicate)).run_if(coop_runs))
            .add_systems(Update, (replication::corpses_out.before(replication::replicate), replication::corpses_in.after(replication::replicate)).run_if(coop_runs))
            .add_systems(Update, far_combat::far_fights.after(areas::coop_areas).before(replication::replicate).run_if(coop_runs))
            // On the slide marker before the camera is placed, so the frame shows its view.
            .add_systems(Update, scene::slide_spot.in_set(nvf_play::PlaySet::Physics).before(nvf_play::control::place_camera).run_if(coop_runs))
            .add_systems(Update, scene::end_own_held_idle.run_if(coop_runs))
            // `tell_ended` always: the main menu's run after a lobby ended has no lobby.
            .add_systems(Update, (leave::guest_leaves.after(take_events).before(crate::handoff::leave).run_if(coop_runs), leave::tell_ended))
            // Skipped before a lobby, their readers may see the last frame's main menu or quit
            // request on the frame one opens: the game is leaving then anyway.
            .add_systems(Last, (leave::host_ends, leave::guest_exit_hold).run_if(coop_runs))
            .init_resource::<LitPuppets>()
            .add_systems(
                Update,
                (stand_ins, second_listener, draw, one_body_each, scene::hide_players_in_scene, peer_lights, swimmers, peer_pipboys, peer_uses, peer_emotes)
                    .chain()
                    .after(nvf_play::PlaySet::Sync)
                    .before(crate::locomotion::walk_test)
                    .run_if(coop_runs),
            )
            // `progress` always: it empties `nvf_play::coop_progress`'s outbox and keeps its
            // role current, in single player too. `codemod_sync::pump` always: it dispatches
            // the code mods' local events in single player too.
            .add_systems(Update, (progress::progress, story::share_story.run_if(coop_runs), codemod_sync::pump).chain().after(take_events));
        error_dialog::add(app);
    }
}

/// On a co-op puppet's root: the systems that would drive an NPC from the simulation
/// (drawing its weapon in alarm, sneaking) leave it to the network.
#[derive(Component)]
pub struct Puppet;

/// On a guest's NPC that the host draws: as [`Puppet`], the systems that would drive it
/// from this game's simulation leave it to the network.
#[derive(Component)]
pub struct Remote;

/// Another player fired a shot (its puppet's attack with a gun), for the world's actors
/// to hear as they hear the player's (`detection`).
#[derive(Message, Clone, Copy, Debug)]
pub struct PuppetShot {
    pub shooter: FormId,
    pub weapon: FormId,
}

/// How far behind the host's newest NPC states a guest draws them: two rounds.
const NPC_DELAY: f32 = 2.0 / net::NPC_HZ as f32;
/// A guest stops following an NPC the host has not drawn for this long (seconds); it
/// stays where it was last drawn.
const NPC_FORGET: f32 = 3.0;
/// Seconds between the readings of the host's NPCs' Health for the guests ([`share_npcs`]):
/// five a second, enough for a health bar to follow a fight without a read every frame [design].
const HEALTH_EVERY: f32 = 0.2;
/// Between two of the host's states of an NPC, a move longer than this (units) and
/// faster than it runs (at most [`NPC_JUMP_SPEED`], units/s) is a script's move, put there at once, not
/// walked [design: no actor of the game runs near 2000 units/s; a sprinting player is
/// a few hundred].
const NPC_JUMP: f32 = 64.0;
const NPC_JUMP_SPEED: f32 = 2000.0;
/// How much faster than its run speed an NPC may move between the host's states before
/// it counts as a jump [design: a run's speed-ups and the states' jitter; the fastest
/// runner seen, a cazador, runs 955 units/s, observed: creature pace logs].
const NPC_RUN_ROOM: f32 = 1.5;
/// States further apart in time than this (seconds) with a move of more than
/// [`NPC_JUMP`] between them: the host did not send it meanwhile (faded out, disabled for
/// the move), so it is put there too. Two rounds of the slowest rate the host sends an
/// actor's pose at (3 Hz, far from the guest: `repl::pose_hz`): at three rounds of
/// [`net::NPC_HZ`] (0.35 s) every pose of a far actor running came after a "gap", and a
/// guest held a far group still and put them 131-166 units on about every 0.36 s
/// [observed: buckallobill, in game, FNV 1.4.0.525].
const NPC_GAP: f32 = 2.0 / SLOWEST_POSE_HZ;
/// How long (seconds) a guest carries a moving NPC on past its newest state, waiting for
/// the next: one round of the slowest pose rate [design].
const NPC_CARRY_ON: f32 = 1.0 / SLOWEST_POSE_HZ;
/// The slowest rate (Hz) the host sends an actor's pose to a guest at (`repl::pose_hz`).
const SLOWEST_POSE_HZ: f32 = 3.0;
/// How many of its own rounds behind its newest state a guest draws an NPC whose states
/// come further apart than [`NPC_DELAY`] allows for, up to [`NPC_DELAY_MAX`] seconds: drawn
/// between two states, not held at the newest until the next comes [design].
const NPC_DELAY_ROUNDS: f32 = 1.5;
const NPC_DELAY_MAX: f32 = 0.6;
/// The time (seconds) a guest takes to go over to another delay when an NPC's states come
/// faster or slower (it comes nearer or into view): the drawn copy runs a little slower
/// or faster meanwhile instead of jumping back or on [design].
const NPC_DELAY_EASE: f32 = 1.0;
/// How far behind its newest state a guest draws an NPC in a fight (aiming, or just
/// attacked): two rounds of the host's top pose rate (`repl::FIGHT_HZ`, 0.1 s), about as far
/// behind as its attacks land on a guest (#6393) [design].
const NPC_FIGHT_DELAY: f32 = 2.0 / nvf_coop::repl::FIGHT_HZ;
/// The time (seconds) a guest takes to go over to [`NPC_FIGHT_DELAY`] or back, quicker than
/// [`NPC_DELAY_EASE`]: a hit has to look as if it came from where the NPC is drawn [design].
const NPC_FIGHT_EASE: f32 = 0.25;
/// The least time between two of an NPC's states on a guest, in rounds of the host's
/// top pose rate (`repl::FIGHT_HZ`) [design: under one round, so stamps on time do not
/// drift later than they came, whatever rate the host sends at; [`NPC_FIGHT_DELAY`] is two
/// rounds, so a spaced state is still blended to].
const NPC_SPACING: f32 = 0.75;
/// The host goes on sending an NPC it stopped drawing this long (seconds), from where its
/// AI has it, longer than a guest's [`NPC_FORGET`] would keep it ([`share_npcs`]).
const NPC_LINGER: f32 = 5.0;
/// For this long after a guest first hears an NPC (seconds), a state with no furniture
/// does not take it off the furniture it is on here (a host after a load
/// sends an actor it draws as off for the frame before it seats it) [design].
const NPC_FIRST_HOLD: f32 = 2.0;

/// The furniture a guest has one of the host's NPCs on: the host's (`heard`: furniture
/// and on it), or, when the host says none within [`NPC_FIRST_HOLD`] of its first state
/// (`young`), the one it is on here (`here`) [design].
fn furniture_here(heard: Option<(u32, bool)>, young: bool, here: Option<u32>) -> Option<(u32, bool)> {
    heard.or_else(|| here.filter(|_| young).map(|f| (f, true)))
}

/// The furniture the host sends for an NPC it draws: the one it is on (`on`: furniture,
/// seated, getting off), none while it gets off, else the one it is being put on at
/// once (`putting_on`, [`Residents::being_put_on`]) as on it.
fn sent_furniture(on: Option<(u32, bool, bool)>, putting_on: Option<u32>) -> (u32, bool) {
    match on {
        Some((_, _, true)) => (0, false),
        Some((f, seated, false)) => (f, seated),
        None => putting_on.map_or((0, false), |f| (f, true)),
    }
}
/// How often every body of the other players is checked for strays (seconds, [`draw`]).
const SWEEP_EVERY: f32 = 1.0;
/// A guest's own actor this near the host (game units, across the floor), which the
/// host's NPCs have not included for [`HIDE_AFTER`] seconds (and the host has been in
/// the place that long), is not in the host's world there ([`not_in_hosts_world`]).
/// Well inside the cells the host draws around it.
const HIDE_REACH: f32 = 3000.0;
const HIDE_AFTER: f32 = 3.0;
/// A guest's own references created at run time are numbered from here, above the
/// host's, which it makes under the host's numbers ([`follow_looks`]).
const GUEST_CREATED: u32 = 0xFF80_0000;

/// One of the host's NPCs as a guest has heard it.
#[derive(Default)]
struct NpcTrack {
    samples: VecDeque<(f32, NpcState)>,
    /// How far behind its newest state it is drawn (seconds; 0 until first drawn):
    /// [`eased_delay`].
    delay: f32,
    /// When its first state was heard (seconds of `Time`): a new host's first states
    /// do not take it off its furniture here ([`furniture_here`]).
    first_heard: Option<f32>,
    /// The attacks and reloads told and played ([`acts`]).
    acts: acts::CopyActs,
    attacked_at: Option<f32>,
    /// The block-hit count played up to (None until the first state).
    blocked: Option<u8>,
}

/// The NPCs traced on host and guest (`NVF_COOP_NPC_TRACE`: hex references,
/// comma-separated). The guest logs each state heard and pose drawn. The host logs
/// sent poses and the guest logs drift up to once a second per reference.
fn traced(r: u32) -> bool {
    static LIST: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| std::env::var("NVF_COOP_NPC_TRACE").map(|v| v.split(',').filter_map(|s| u32::from_str_radix(s.trim(), 16).ok()).collect()).unwrap_or_default())
        .contains(&r)
}

/// How far behind its newest state a guest draws an NPC this frame (seconds): from
/// `delay`, eased over [`NPC_DELAY_EASE`] towards [`NPC_DELAY_ROUNDS`] of the time between
/// its states (`spacing`), at least [`NPC_DELAY`] and at most [`NPC_DELAY_MAX`].
fn eased_delay(delay: f32, spacing: f32, dt: f32) -> f32 {
    let target = (spacing * NPC_DELAY_ROUNDS).clamp(NPC_DELAY, NPC_DELAY_MAX);
    if delay <= 0.0 {
        return target;
    }
    delay + (target - delay) * (dt / NPC_DELAY_EASE).clamp(0.0, 1.0)
}

/// [`eased_delay`] for an NPC that may be in a fight (`fighting`): then it is drawn
/// [`NPC_FIGHT_DELAY`] behind when its states come that fast, and goes over to it (and
/// back) within [`NPC_FIGHT_EASE`].
fn eased_npc_delay(delay: f32, spacing: f32, dt: f32, fighting: bool) -> f32 {
    if !fighting {
        return eased_delay(delay, spacing, dt);
    }
    let target = (spacing * NPC_DELAY_ROUNDS).clamp(NPC_FIGHT_DELAY, NPC_DELAY_MAX);
    if delay <= 0.0 {
        return target;
    }
    delay + (target - delay) * (dt / NPC_FIGHT_EASE).clamp(0.0, 1.0)
}

impl NpcTrack {
    /// Whether it is in a fight as its newest state has it: aiming, or it attacked within
    /// [`AIM_AFTER_ATTACK`] (a dead one is not).
    fn fighting(&self, now: f32) -> bool {
        let Some((_, s)) = self.samples.back() else { return false };
        !s.has(npc_flag::DEAD) && (s.has(npc_flag::AIMING) || self.attacked_at.is_some_and(|at| now - at < AIM_AFTER_ATTACK))
    }

    /// The time between its states as they came (seconds; [`NPC_DELAY`]'s round when
    /// fewer than two).
    fn spacing(&self) -> f32 {
        match (self.samples.front(), self.samples.back()) {
            (Some((a, _)), Some((b, _))) if self.samples.len() > 1 => (b - a) / (self.samples.len() - 1) as f32,
            _ => 1.0 / net::NPC_HZ as f32,
        }
    }

    /// A state heard at `now`. States heard in one frame (one late, the next on time) are
    /// spaced [`NPC_SPACING`] of a round apart, not given the same time: blended over no
    /// time, the second was put on at once, and a runner at about 516 units/s on a guest
    /// was put 48-56 units on in one frame again and again [observed: buckallobill, in game, FNV 1.4.0.525].
    fn heard(&mut self, now: f32, n: NpcState) {
        self.first_heard.get_or_insert(now);
        let at = self.samples.back().map_or(now, |&(last, _)| now.max(last + NPC_SPACING / nvf_coop::repl::FIGHT_HZ));
        self.acts.counted(n.attacks, now);
        self.samples.push_back((at, n));
        while self.samples.len() > 8 {
            self.samples.pop_front();
        }
    }

    /// Where to draw it at `t`: feet and heading blended between the states either side.
    /// `top`: the fastest it moves walking or running (units/s); a move faster than that
    /// (and longer than [`NPC_JUMP`]) is a jump.
    /// Past its newest state while it was moving: carried on as it went between its last
    /// two states, for at most [`NPC_CARRY_ON`] seconds, rather than held there until the
    /// next comes. When its states come further apart all at once (from 10 Hz to 3 Hz as
    /// it goes far from the guest), its delay is still short and the newest state is
    /// passed: a guest held an NPC and put it 22-65 units on about every 0.35 s for a
    /// second or two [observed: buckallobill, in game, FNV 1.4.0.525].
    fn carried_on(&self, t: f32, top: f32) -> Option<([f32; 3], f32, bool)> {
        let n = self.samples.len();
        let ((ta, a), (tb, b)) = (*self.samples.get(n.checked_sub(2)?)?, *self.samples.back()?);
        let span = tb - ta;
        let gap = (0..3).map(|k| (b.feet[k] - a.feet[k]).powi(2)).sum::<f32>().sqrt();
        if !b.has(npc_flag::MOVING) || a.space != b.space || span <= 1e-3 || span > NPC_GAP || gap / span > top {
            return None;
        }
        let k = (t - tb).clamp(0.0, NPC_CARRY_ON) / span;
        Some((std::array::from_fn(|i| b.feet[i] + (b.feet[i] - a.feet[i]) * k), b.heading, true))
    }

    fn pose(&self, t: f32, top: f32) -> Option<([f32; 3], f32, bool)> {
        let last = self.samples.back()?.1;
        let (a, b, f) = match self.samples.iter().position(|(at, _)| *at > t) {
            None => return Some(self.carried_on(t, top).unwrap_or((last.feet, last.heading, false))),
            Some(0) => return Some((self.samples[0].1.feet, self.samples[0].1.heading, false)),
            Some(i) => {
                let (ta, a) = self.samples[i - 1];
                let (tb, b) = self.samples[i];
                // Put there, not walked there: a script's move between two states
                // (MoveTo, MoveToMarkerWithFade) or a trip into another space is drawn
                // where it ends once its time comes. Blended, Kimball's fade move at the
                // Hoover Dam slid across on a guest at 1069 units/s.
                let gap = (0..3).map(|k| (b.feet[k] - a.feet[k]).powi(2)).sum::<f32>().sqrt();
                if a.space != b.space || (gap > NPC_JUMP && (gap / (tb - ta).max(1e-4) > top || tb - ta > NPC_GAP)) {
                    return Some(if t < tb { (a.feet, a.heading, false) } else { (b.feet, b.heading, false) });
                }
                (a, b, ((t - ta) / (tb - ta).max(1e-4)).clamp(0.0, 1.0))
            }
        };
        let feet = std::array::from_fn(|k| a.feet[k] + (b.feet[k] - a.feet[k]) * f);
        let turn = (b.heading - a.heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        Some((feet, a.heading + turn * f, b.has(npc_flag::MOVING)))
    }
}

impl Coop {
    /// The reference player `id`'s puppet is drawn with on this screen (its actor's on
    /// the host, else [`PUPPET_REF`] + its id), for `match_end.rs`.
    pub(crate) fn puppet_reference(&self, id: u8) -> u32 {
        self.peers.get(&id).map_or(PUPPET_REF + id as u32, |p| p.reference(id))
    }

    pub(crate) fn is_host(&self) -> bool {
        self.link.as_ref().is_some_and(Link::is_host)
    }

    /// A host's: how many guests are in its game.
    pub(crate) fn guest_count(&self) -> usize {
        if self.is_host() { self.peers.len() } else { 0 }
    }

    pub(crate) fn is_guest(&self) -> bool {
        self.link.as_ref().is_some_and(|l| !l.is_host())
    }

    /// A guest's: where the host's player is, as last heard (the quest pilot's follower,
    /// `pilot.rs`). None while not joined, or the host is lost.
    pub(crate) fn host_spot(&self) -> Option<(Place, [f32; 3])> {
        if !self.is_guest() || self.host_lost {
            return None;
        }
        self.host.map(|s| (s.place, s.feet))
    }

    /// A guest's view of whether the host's NPC `r` has its weapon (a creature, its
    /// stance) out, by its newest state; None for one the host does not send.
    pub(crate) fn host_drawn(&self, r: u32) -> Option<bool> {
        if !self.is_guest() {
            return None;
        }
        self.npcs.get(&r)?.samples.back().map(|(_, s)| s.has(npc_flag::DRAWN))
    }

    /// A guest's view of the host's foes: the host's NPCs whose newest state says hostile
    /// to a player, standing (not dead or knocked down), with where they stand and their
    /// cell or worldspace (`NpcState::space`). Empty for a host or a lost one.
    pub(crate) fn host_foes(&self) -> Vec<(u32, [f32; 3], u32)> {
        if !self.is_guest() || self.host_lost {
            return Vec::new();
        }
        self.npcs
            .iter()
            .filter_map(|(&r, t)| t.samples.back().map(|(_, s)| (r, *s)))
            .filter(|(_, s)| s.hostile && !s.has(npc_flag::DEAD) && !s.has(npc_flag::KNOCKED))
            .map(|(r, s)| (r, s.feet, s.space))
            .collect()
    }

    /// Discard the old run's positions and action counts. Retire its body too so a
    /// clip already playing cannot continue while we wait for the first new state.
    fn restart_peer(&mut self, id: u8, fighters: &mut Fighters) {
        if let Some(p) = self.peers.get_mut(&id) {
            fighters.set_puppet(p.reference(id), None);
            p.undraw();
            p.samples.clear();
            p.played_attack = None;
            p.told = None;
            p.attacked_at = None;
            p.blocked = None;
        }
    }

    /// Open a lobby on `port` ([`connect::host_link`]) with the host's choices: an online
    /// code is asked for, else the router, for an address code. `again`: the online code and
    /// secret of the lobby a load restarted, taken back; the address code of one is kept.
    /// A guest's: what the session says of its host (lost, restarting for a load, back,
    /// gone), and the note the corner shows for it. A host that loads a save says so first
    /// (`Link::hand_over`): the guest waits for its new run, says why, and once the new run
    /// welcomes it back is taken beside the host again (`rejoin`), wherever the save put it;
    /// a new run that never comes ends the lobby as a host that left does (#5908) [design:
    /// our own words].
    fn host_event(&mut self, e: &Event) -> Option<String> {
        let host = self.peers.get(&0).map_or_else(|| label(0, ""), |p| label(0, &p.name));
        match e {
            Event::HostRestarting => {
                info!("co-op: {host} is loading a save: waiting for the host's new run");
                self.host_lost = true;
                self.host_restarting = true;
                Some(trf("{host} is loading a save: waiting for their game", &[("host", &host)]))
            }
            Event::HostLost => {
                self.host_lost = true;
                // Said once, as the restart was told (no HostLost follows one).
                (!self.host_restarting).then(|| tr("Lost the host: reconnecting").into())
            }
            Event::HostBack => {
                self.host_lost = false;
                if std::mem::take(&mut self.host_restarting) {
                    info!("co-op: the host's new run welcomed this guest back: beside the host again once it has settled");
                    self.trip_again = true;
                    // The host's place as its new run sends it, not the old run's.
                    self.host = None;
                    self.host_place = None;
                    Some(trf("Reconnected to {host}: back in their game", &[("host", &host)]))
                } else {
                    Some(tr("Reconnected to the host").into())
                }
            }
            Event::HostGone => {
                self.host = None;
                self.ended = true;
                if std::mem::take(&mut self.host_restarting) {
                    info!("co-op: the host's new run never came back after its load: the lobby ended");
                    Some(trf("{host}'s lobby ended: their game did not come back from loading the save", &[("host", &host)]))
                } else {
                    Some(tr("The host's game has ended").into())
                }
            }
            _ => None,
        }
    }

    fn start_hosting(&mut self, port: u16, again: Option<(String, String)>) {
        match connect::host_link(port, &self.name, &self.host_options, &self.place, self.friendly_fire, again.as_ref()) {
            Ok((link, control)) => {
                self.link = Some(link);
                self.session_seen = true;
                self.port = port;
                self.listing_sent = None;
                let online = test_service::service().is_some();
                // The address code a load's restart carried (the router's port is still open).
                let kept = std::env::var(connect::CODE_ENV).ok().and_then(|c| Some((nvf_coop::code::Lobby::decode(&c)?, c))).filter(|(l, _)| l.port == port && !online);
                match (again, kept) {
                    (Some((code, secret)), _) if online => {
                        self.code = Some(code);
                        self.secret = Some(secret);
                        self.online_pending = false;
                    }
                    (_, Some((lobby, code))) => {
                        if let Some(l) = &self.link {
                            l.set_lobby(lobby.key());
                        }
                        info!("co-op: lobby code {code} again (a load restarted the game)");
                        self.code = Some(code);
                        self.opened = std::env::var_os(connect::OPENED_ENV).is_some();
                    }
                    _ => {
                        self.online_pending = online;
                        if !online {
                            self.reaching = Some(connect::reach_out(port));
                        }
                    }
                }
                self.control = Some(control);
            }
            Err(why) => {
                warn!("co-op: {why}");
                self.note = Some(why);
            }
        }
    }

    /// The lobby a load handed over could not be hosted again (its port taken, say): the
    /// host's lobby screen says so in place of the bare reason, and the lobby is forgotten,
    /// so a later load does not try it again; its guests, waiting for this run, are told the
    /// lobby ended once their wait is over (`host_event`) (#5908) [design: our own words].
    fn not_hosted_again(&mut self) {
        if self.link.is_some() {
            return;
        }
        let why = self.note.take().unwrap_or_default();
        warn!("co-op: the lobby the load handed over could not be opened again: {why}");
        self.note = Some(trf("The lobby could not be opened again after loading the save ({why}): create a new one to play together", &[("why", &why)]).to_string());
        connect::forget_lobby();
    }

    /// Open a lobby on this PC's loopback only, for split screen's player 2: its port and
    /// secret (`secret`, or a new one, as a load's restart keeps the one it had). No router
    /// port is asked for and nothing off this PC can reach it ([`loopback::Udp`]).
    pub(crate) fn host_local(&mut self, secret: Option<SharedSecret>) -> Result<(u16, u64), String> {
        if self.link.is_some() {
            // The lobby is open already.
            return self.local.ok_or_else(|| "a lobby is open already".to_string());
        }
        let secret = match secret {
            Some(s) => s,
            None => SharedSecret::random().map_err(|e| e.to_string())?,
        };
        let transport = loopback::Udp::host(0).map_err(|e| format!("no loopback port: {e}"))?;
        let port = transport.local_addr().map_err(|e| e.to_string())?.port();
        // Together: the network's side can be opened beside it later ([`Coop::open_online`]).
        let session = Session::host_on(Box::new(nvf_coop::seam::Together::new(Box::new(transport))), Box::new(nvf_coop::seam::TogetherAdmission::new(Box::new(secret))));
        let link = Link::new(session).map_err(|e| format!("no network thread: {e}"))?;
        link.set_name(&self.name);
        link.set_join_profile(nvf_build::describe(), &connect::plugins());
        self.link = Some(link);
        self.session_seen = true;
        self.local = Some((port, secret.value()));
        info!("co-op: hosting for this PC only (127.0.0.1:{port}, split screen): no router port, no firewall prompt");
        Ok((port, secret.value()))
    }

    /// Split screen's lobby opened to online players: a code is asked of the matchmaking
    /// service the normal way (join approval as the host's choices say), and guests join
    /// beside player 2. A failure is shown as the page's note, and the lobby stays local.
    pub(crate) fn open_online(&mut self, o: HostOptions) {
        if !self.local_only() || self.control.is_some() {
            return;
        }
        let Some(service) = test_service::service() else {
            self.note = Some(tr("Co-op connection is set to LAN only: change it in Settings to open this lobby to online players.").into());
            return;
        };
        self.host_options = o;
        match connect::network_side(&service, connect::online_port(), &self.name, &self.host_options, &self.place, self.friendly_fire) {
            Ok((transport, admission, control)) => {
                if self.link.as_ref().is_some_and(|l| l.open_network(transport, admission)) {
                    self.control = Some(control);
                    self.online_pending = true;
                    self.code = None;
                    self.note = None;
                    self.listing_sent = None;
                    info!("co-op: split screen's lobby opened to online players: asking {service} for a code");
                } else {
                    self.note = Some(tr("This lobby cannot be opened to online players.").into());
                }
            }
            Err(why) => {
                warn!("co-op: {why}");
                self.note = Some(why);
            }
        }
    }

    /// Split screen's lobby closed to online players again: its online guests are told, the
    /// code is given back, player 2 stays. `why`: shown as the page's note (a failure).
    pub(crate) fn close_online(&mut self, why: Option<String>) {
        if !self.local_only() || self.control.is_none() {
            return;
        }
        if let Some(l) = &self.link {
            l.close_network();
        }
        self.control = None;
        self.online_pending = false;
        self.asking.clear();
        self.code = None;
        self.secret = None;
        self.listing_sent = None;
        connect::forget_code();
        self.note = why;
        info!("co-op: split screen's lobby closed to online players (player 2 stays)");
    }

    /// Whether this game hosts a lobby for this PC only ([`Coop::host_local`]).
    pub(crate) fn local_only(&self) -> bool {
        self.is_host() && self.local.is_some()
    }

    /// A guest whose host's game came back from a load's restart on another loopback port:
    /// it asks there at once, keeping its place. True when the host moved.
    pub(crate) fn follow_host(&self, at: std::net::SocketAddr) -> bool {
        self.link.as_ref().is_some_and(|l| !l.is_host() && at.ip().is_loopback() && l.move_host(at))
    }

    fn stop_hosting(&mut self) {
        // Dropping the link says goodbye to the guests.
        self.local = None;
        self.link = None;
        self.control = None;
        if self.opened {
            connect::close_router(self.port);
        }
        self.opened = false;
        self.reaching = None;
        self.online_pending = false;
        self.asking.clear();
        self.forms_set = false;
        self.rules_set = false;
        self.hello_drops = (0, 0.0);
        self.state_logged.clear();
        self.code = None;
        self.note = None;
        self.secret = None;
        self.listing_sent = None;
        connect::forget_lobby();
        self.forget_peers();
        self.progress.reset();
        self.story = Default::default();
    }

    /// Join the lobby `at` names: split screen's lobby on this PC's loopback
    /// (`127.0.0.1:<port>#<secret>`, [`crate::split::parse_join`]) over
    /// [`loopback::Udp`] with its secret, any other code through [`connect::guest_link`],
    /// with the password typed.
    fn start_joining(&mut self, at: &str) {
        if let Some((addr, secret)) = crate::split::parse_join(at) {
            // One token for every run of player 2's game in this lobby (`split::p2_token`).
            let token = crate::split::p2_token(secret);
            let (Some(secret), Ok(transport)) = (SharedSecret::new(secret), loopback::Udp::guest()) else {
                self.fail("No loopback port to join from.");
                return;
            };
            match Link::new(Session::join_on(Box::new(transport), Box::new(secret), &[addr], 0, &self.name, token)) {
                Ok(link) => {
                    info!("co-op: joining the lobby on this PC at {addr} (split screen)");
                    link.set_join_profile(nvf_build::describe(), &connect::plugins());
                    self.progress.places.reset_guest();
                    self.link = Some(link);
                    self.session_seen = true;
                    self.control = None;
                    self.join_lan_port = None;
                    self.joining = Joining::Finding;
                    self.finding_since = None;
                    self.awaiting_host = false;
                }
                Err(e) => self.fail(&format!("No network thread: {e}")),
            }
            return;
        }
        match connect::guest_link(at, &self.name, &self.join_password) {
            Ok((link, control, lan_port)) => {
                self.join_lan_port = lan_port;
                self.joined_code = Some(at.to_string());
                self.progress.places.reset_guest();
                self.link = Some(link);
                self.session_seen = true;
                self.control = Some(control);
                self.joining = Joining::Finding;
                self.finding_since = None;
                self.awaiting_host = false;
            }
            Err(err) => self.fail_detailed(*err),
        }
    }

    /// A guest's run that a load started goes straight back to the host the run before it
    /// was with (`r`), as guests do after a host's own load: no matchmaking service, so the
    /// host is not asked about this game again. `code` is the lobby's, joined by when the
    /// host does not answer there ([`GoBack`]).
    fn start_going_back(&mut self, code: &str, r: &nvf_coop::stack::Resume) {
        self.carried = Some((code.to_string(), *r));
        match connect::guest_link_again(r, &self.name) {
            Ok((link, control)) => {
                self.joined_code = Some(code.to_string());
                self.link = Some(link);
                self.session_seen = true;
                self.control = Some(control);
                self.joining = Joining::Finding;
                self.finding_since = None;
                self.awaiting_host = false;
                self.going_back = Some((code.to_string(), r.host));
            }
            Err(why) => {
                info!("co-op: cannot go straight back to the host at {} ({why}): joining {code} again", r.host);
                self.start_joining(code);
            }
        }
    }

    /// A join that did not happen: what the join screen says (in the chosen language where it has a line), logged too.
    fn fail(&mut self, why: &str) {
        self.fail_detailed(nvf_coop::join_error::JoinError::other(why));
    }

    fn fail_detailed(&mut self, mut err: nvf_coop::join_error::JoinError) {
        info!("co-op: not joined: {}", err.summary);
        let shown = fnv_util::words::tr_str(&err.summary).to_string();
        err.summary = shown.clone();
        self.untold_failure = Some(shown.clone());
        self.pending_error_popup = Some(err);
        self.joining = Joining::Failed(shown);
    }

    /// The reason of a join that failed since the last call, to show in the world when the
    /// lobby screen is not open (`screen_open`): its Join and Browse pages show
    /// [`Joining::Failed`] themselves. A join a load restarted fails while the player is
    /// in the world, so before, its reason reached the log only (#6312) [design].
    fn failure_to_tell(&mut self, screen_open: bool) -> Option<String> {
        self.untold_failure.take().filter(|_| !screen_open)
    }

    fn stop_joining(&mut self) {
        self.joined_code = None;
        self.going_back = None;
        self.carried = None;
        self.link = None;
        self.control = None;
        self.awaiting_host = false;
        self.state_logged.clear();
        self.joining = Joining::Idle;
        self.host = None;
        self.host_lost = false;
        self.forget_peers();
        self.progress.reset();
        self.story = Default::default();
    }

    /// The other players are gone from this game: every body of theirs is taken away on
    /// the next frame, and their aims with them ([`draw`]).
    fn forget_peers(&mut self) {
        for (id, p) in std::mem::take(&mut self.peers) {
            self.strays.extend(p.references(id));
        }
    }
}

/// The guest an event starts over for the host: one that joined, left, or came back as a
/// game started again (a crash or restart within the grace keeps its slot, with a new
/// token: `Event::Restarted`) numbers its invitations and deals from the start again. A
/// known token's Hello (the host was silent a while) is not that: its session goes on.
fn guest_started_over(e: &Event, is_host: bool) -> Option<u8> {
    match *e {
        Event::Joined { id, .. } | Event::Left(id) | Event::Restarted { id } if is_host && id != 0 => Some(id),
        _ => None,
    }
}

/// A player left or joined: the host forgets its duels, trades and deals (`social::Open`).
fn forget_player(open: &social::Open, id: u8) {
    open.forget(id);
}

/// What the Co-op page shows of this game's lobby. Split screen's lobby for this PC only
/// (`local_only`) asks for no code until it is opened to online players.
fn hosting_of(coop: &Coop) -> Hosting {
    match (&coop.code, coop.is_host()) {
        (Some(code), true) => Hosting::Open { code: code.clone(), note: coop.note.clone() },
        (None, true) if coop.local_only() && coop.control.is_none() => Hosting::Local { note: coop.note.clone() },
        (None, true) => Hosting::Open { code: tr("(asking for a code...)").into(), note: coop.note.clone() },
        _ => Hosting::Off,
    }
}

/// The host's own load order, for the checks of what guests send (`nvf_coop::guard`): a
/// weapon must be a weapon, a worn item armour, furniture a placed furniture reference,
/// a place a cell or worldspace the host has, and an item one a player can carry.
struct HostForms {
    forms: &'static fnv_sim::forms::FormStore,
    refs: &'static fnv_sim::refs::RefTable,
}

impl HostForms {
    fn sig(&self, form: u32) -> Option<[u8; 4]> {
        self.forms.sig(FormId(form))
    }
}

/// The records a player can carry, drop and pick up (`FormCheck::item`): the record
/// types of inventory objects, with casino chips and caps (CHIP, CMNY) and weapon mods
/// (IMOD) [design].
const ITEM_SIGS: [[u8; 4]; 11] = [*b"ALCH", *b"AMMO", *b"ARMO", *b"BOOK", *b"KEYM", *b"MISC", *b"WEAP", *b"NOTE", *b"CHIP", *b"CMNY", *b"IMOD"];

impl FormCheck for HostForms {
    fn carriable(&self, form: u32) -> bool {
        self.sig(form) == Some(*b"WEAP")
    }
    fn wearable(&self, form: u32) -> bool {
        self.sig(form) == Some(*b"ARMO")
    }
    fn furniture(&self, reference: u32) -> bool {
        self.refs.get(FormId(reference)).is_some_and(|r| self.sig(r.base.0) == Some(*b"FURN"))
    }
    fn place(&self, place: Place) -> bool {
        match place {
            Place::Interior(cell) => self.sig(cell) == Some(*b"CELL"),
            Place::Exterior(world) => self.sig(world) == Some(*b"WRLD"),
        }
    }
    fn item(&self, form: u32) -> bool {
        self.sig(form).is_some_and(|s| ITEM_SIGS.contains(&s))
    }
    fn item_data(&self, form: u32, data: &nvf_coop::repl::ItemData) -> bool {
        // A mod only in a slot the weapon has (WMI1 to WMI3, bits 1, 2, 4); an owner the
        // host's data has [design].
        let slots = nvf_play::coop_social::mod_slots(self.forms, FormId(form));
        // A magazine only in a weapon.
        let weapon = self.forms.item(FormId(form)).is_some_and(|i| i.weapon_traits.is_some());
        data.mods & !slots == 0 && (data.magazine.is_none() || weapon) && data.owner.is_none_or(|o| self.sig(o).is_some())
    }
    fn caravan_card(&self, form: u32) -> bool {
        self.sig(form) == Some(*b"CCRD")
    }
    fn explosion(&self, form: u32) -> bool {
        self.sig(form) == Some(*b"EXPL")
    }
    fn impact(&self, form: u32) -> bool {
        self.sig(form) == Some(*b"IPCT")
    }
    fn ammo(&self, form: u32) -> bool {
        self.sig(form) == Some(*b"AMMO")
    }
    fn actor(&self, reference: u32) -> bool {
        // By the placed reference's own signature: ACHR and ACRE, whatever the base is (an
        // NPC_ or CREA, or a leveled LVLN or LVLC, which is most generic NPCs and creatures).
        self.refs.get(FormId(reference)).is_some_and(|r| matches!(&r.sig, b"ACHR" | b"ACRE"))
    }
}

/// Give the host's checks its load order once the world is loaded, and the world's rules
/// (`nvf_coop::world`) once a lobby is hosted.
fn host_forms(mut coop: ResMut<Coop>, sim: Option<Res<nvf_play::sim::SimState>>) {
    if coop.forms_set || !coop.is_host() {
        return;
    }
    let Some(sim) = sim else { return };
    let check: Arc<dyn FormCheck> = Arc::new(HostForms { forms: sim.forms, refs: sim.refs });
    // The duels and trades the host saw begin, which its checks on the players' actions use.
    let open = social::Open::default();
    coop.social_open = open.clone();
    let coop = &mut *coop;
    if let Some(link) = &coop.link {
        link.set_forms(Some(check));
        nvf_coop::world::add_world_rules(&mut |kind, rule| link.add_rule(kind, rule));
        // The players' actions' rules and the emote's bounds (`social::host_rules`).
        link.add_rule(nvf_coop::action::Actions::kind(), Box::new(social::host_rules(open)));
        link.add_rule(nvf_coop::guard::Kind::State, Box::new(social::EmoteBounds));
        coop.forms_set = true;
        info!("co-op: the host checks guests' forms by its load order, and their world messages by its rules");
    }
}

/// The host's checks on what guests send of shared progress, added as soon as the lobby's
/// link is there: not after the world loads, so no guest item passes unchecked meanwhile
/// (a kind with no rule is let through). Made again for each lobby the host opens
/// ([`Coop::stop_hosting`] forgets them).
fn host_progress_rules(mut coop: ResMut<Coop>) {
    if coop.rules_set || !coop.is_host() {
        return;
    }
    let coop = &mut *coop;
    if let Some(link) = &coop.link {
        coop.progress.checks.set_lines(fnv_game::coop_questlines::LINES.len());
        for (kind, rule) in coop.progress.checks.rules() {
            link.add_rule(kind, rule);
        }
        coop.rules_set = true;
    }
}

/// The lobby screen's view of the player's progress: the shared story, the script runtime and the solo save base.
type LobbyProgressParams<'a> = (Option<Res<'a, nvf_play::coop_progress::CoopProgress>>, Option<Res<'a, nvf_play::script::ScriptState>>, Option<Res<'a, nvf_play::save::SoloBase>>);

/// The lobby screens' asks, and what they show.
#[allow(clippy::too_many_arguments)]
fn lobby(
    time: Res<Time<Real>>,
    mut coop: ResMut<Coop>,
    mut asks: MessageReader<LobbyRequest>,
    mut state: ResMut<LobbyState>,
    (switch, split): (Res<CoopSwitch>, Option<Res<nvf_play::split_screen::SplitScreen>>),
    (progress, script, solo): LobbyProgressParams,
    (main_menu, mut loads): (Option<Res<nvf_play::main_menu::MainMenu>>, MessageWriter<nvf_play::save::LoadRequest>),
) {
    let now = time.elapsed_secs();
    let real_now = time.elapsed_secs_f64();
    let coop = &mut *coop;
    for ask in asks.read() {
        match ask {
            LobbyRequest::Create(_) if !switch.on => info!("co-op: the Co-op switch is off: no lobby"),
            LobbyRequest::Create(_) if coop.is_guest() => info!("co-op: in another player's lobby: leave it to open one"),
            LobbyRequest::Create(o) if coop.link.is_none() => {
                coop.host_options = o.clone();
                coop.start_hosting(DEFAULT_PORT, None);
            }
            LobbyRequest::Create(_) => {}
            // One in flight, or one asked less than 2 s ago (the service's limit): the list
            // shown stays.
            LobbyRequest::Browse(_) if coop.browse_job.is_some() || now - coop.browse_at < browse::BROWSE_EVERY => {}
            LobbyRequest::Browse(q) => match browse::start(q) {
                Some(job) => {
                    coop.browse_at = now;
                    coop.browse_job = Some(job);
                    coop.browse = Browse::Loading;
                }
                None => coop.browse = Browse::Failed(tr("The lobby browser needs the matchmaking service: Co-op connection is LAN only, or the service is turned off.").into()),
            },
            LobbyRequest::Report { code } => match browse::report(code) {
                Some(job) => {
                    coop.report_job = Some(job);
                    coop.report_code = code.clone();
                }
                None => coop.report_note = Some((code.clone(), tr("The report needs the matchmaking service.").into())),
            },
            LobbyRequest::Favourite { host_fp, on } => {
                browse::set_favourite(&mut coop.favourites, host_fp, *on);
                info!("co-op: host {host_fp} {} the favourites", if *on { "added to" } else { "taken off" });
                if let Browse::Ready(rows) = &mut coop.browse {
                    for r in rows.iter_mut().filter(|r| r.host_fp == *host_fp) {
                        r.favourite = *on;
                    }
                }
            }
            LobbyRequest::OpenOnline(o) if coop.local_only() => coop.open_online(o.clone()),
            LobbyRequest::OpenOnline(_) => {}
            LobbyRequest::CloseOnline if coop.local_only() => coop.close_online(None),
            LobbyRequest::CloseOnline => {}
            LobbyRequest::Close if coop.is_host() => {
                coop.stop_hosting();
                info!("co-op: lobby closed");
            }
            LobbyRequest::Close => {}
            // A guest in the host's world autosaves its own game first and goes back to it
            // (`leave::guest_leaves`): what it earned beside the host is in that save.
            LobbyRequest::Leave if coop.is_guest() && solo.as_deref().is_some_and(|s| s.0.is_some()) => {
                if matches!(coop.leaving, leave::Leaving::No) {
                    info!("co-op: leaving the lobby: autosaving this player's own game first");
                    coop.leaving = leave::Leaving::Left { since: real_now, asked: false };
                }
            }
            LobbyRequest::Leave if coop.is_guest() => {
                coop.stop_joining();
                info!("co-op: left the lobby");
            }
            LobbyRequest::Leave => {}
            LobbyRequest::Find { .. } if !switch.on => info!("co-op: the Co-op switch is off: not joining"),
            LobbyRequest::Find { .. } if coop.is_host() => info!("co-op: close your own lobby to join another"),
            // From the main menu there is no world to join in: the newest save is loaded
            // and its run joins (#5019); with no save, there is no character to bring. The
            // host answers first: the save loads only once it welcomed this game, and a join
            // it turns away stays on the Join screen with the reason (#7278, [`menu_join_step`]).
            LobbyRequest::Find { code, password } if at_main_menu(main_menu.as_deref()) => match main_menu.as_deref().and_then(|m| m.newest()) {
                Some(save) => {
                    info!("co-op: joining {code} from the main menu: {} loads once the host lets this game in", save.display());
                    coop.join_password = password.clone();
                    coop.stop_joining();
                    coop.start_joining(code);
                    if coop.joining == Joining::Finding {
                        coop.load_on_welcome = Some((save.to_path_buf(), code.clone(), password.clone()));
                    }
                }
                None => coop.fail("Joining needs a character: start a New Game, then join from the pause menu's Co-op."),
            },
            LobbyRequest::Find { code, password } => {
                coop.join_password = password.clone();
                coop.stop_joining();
                coop.start_joining(code);
            }
            LobbyRequest::Kick { id, ban } if coop.is_host() => {
                let done = coop.link.as_ref().is_some_and(|l| l.kick(*id, *ban));
                let who = coop.peers.get(id).map_or_else(|| label(*id, ""), |p| label(*id, &p.name));
                match (done, *ban) {
                    (true, true) => info!("co-op: {who} (player {id}) kicked and banned while this lobby lasts"),
                    (true, false) => info!("co-op: {who} (player {id}) kicked"),
                    (false, _) => info!("co-op: {who} (player {id}): not kicked (no such guest, or no key to ban)"),
                }
            }
            LobbyRequest::Kick { .. } => {}
            LobbyRequest::Admit { peer, yes } if coop.is_host() => {
                if let Some(c) = &coop.control {
                    c.admit(*peer, *yes);
                }
                coop.asking.retain(|(p, _)| p != peer);
            }
            LobbyRequest::Admit { .. } => {}
            // A guest's quest sync choices: `nvf_play::coop_progress` keeps them.
            LobbyRequest::QuestSync(_) | LobbyRequest::SitOut { .. } => {}
            LobbyRequest::Cancel => {
                if coop.joining == Joining::Finding {
                    coop.stop_joining();
                }
                if matches!(coop.joining, Joining::Failed(_)) {
                    coop.joining = Joining::Idle;
                }
            }
        }
    }
    // The Browse tab's answer, and a report's.
    if let Some(b) = coop.browse_job.as_ref().and_then(|j| browse::poll(j, &connect::load_order(), &coop.favourites)) {
        coop.browse = b;
        coop.browse_job = None;
    }
    if let Some(r) = coop.report_job.as_ref().and_then(browse::report_done) {
        coop.report_job = None;
        let said = match r {
            Ok(()) => tr("Lobby reported. Thank you.").to_string(),
            Err(why) => trf("The report did not go through: {why}", &[("why", &why)]),
        };
        coop.report_note = Some((coop.report_code.clone(), said));
    }
    // The host's listing follows its place and friendly fire (sent when it changes).
    if coop.is_host() && browse::listed(&coop.host_options) {
        let now_listing = (coop.host_options.public, browse::title(&coop.host_options, &coop.name), coop.place.clone(), coop.friendly_fire);
        if coop.listing_sent.as_ref() != Some(&now_listing) {
            if let Some(c) = &coop.control {
                c.set_listing(now_listing.0, &now_listing.1, &now_listing.2, now_listing.3);
            }
            coop.listing_sent = Some(now_listing);
        }
    }
    // A guest's run that a load started, asking at its host's address: welcomed there, or
    // on to the join by code.
    if let Some((code, host)) = coop.going_back.clone() {
        let since = *coop.finding_since.get_or_insert(now);
        let found = coop.joining == Joining::Found || coop.link.as_ref().is_some_and(|l| l.id().is_some());
        match matches!(coop.joining, Joining::Finding | Joining::Found).then(|| going_back_step(found, now - since)) {
            Some(GoBack::Wait) => {}
            Some(GoBack::Back) => {
                info!("co-op: back with the host at {host} after {:.1} s: straight to its address, the matchmaking service was not asked", now - since);
                coop.going_back = None;
            }
            Some(GoBack::ByCode) => {
                info!("co-op: no answer from the host at {host} in {GO_BACK_FOR:.0} s: joining {code} again");
                coop.going_back = None;
                coop.link = None;
                coop.control = None;
                coop.start_joining(&code);
            }
            // The join ended some other way (left, failed).
            None => coop.going_back = None,
        }
    }
    // A guest's search: answered (`take_events`), or given up.
    if coop.joining == Joining::Finding {
        let since = *coop.finding_since.get_or_insert(now);
        if coop.link.as_ref().is_some_and(|l| l.id().is_some()) {
            coop.joining = Joining::Found;
        } else if connect::waited_too_long(coop, since, now) {
            coop.link = None;
            coop.control = None;
            coop.fail_detailed(nvf_coop::join_error::JoinError::unreachable(
                tr("No answer from the host: check the code, and that their lobby is open."),
                coop.join_lan_port,
            ));
        }
    }
    match menu_join_step(coop.load_on_welcome.is_some(), &coop.joining) {
        MenuJoin::Wait => {}
        MenuJoin::Forget => coop.load_on_welcome = None,
        MenuJoin::Load => {
            if let Some((save, code, password)) = coop.load_on_welcome.take() {
                info!("co-op: the host let this game in: loading {} to join with", save.display());
                // Keep the welcomed guest until hand_over_on_load can carry its route.
                // A join without a network code still uses its existing code-only handoff.
                if coop.joined_code.is_none() {
                    coop.link = None;
                    coop.control = None;
                    carry_join(&code, &password);
                    carry_resume(None);
                    coop.joining = Joining::Finding;
                    coop.finding_since = None;
                }
                loads.write(nvf_play::save::LoadRequest { path: save });
            }
        }
    }
    let hosting = hosting_of(coop);
    let mut players = Vec::new();
    if coop.link.is_some() {
        // Who shares quest progress and the questlines each sits out
        // (docs/design/coop-quest-sync.md §5): a guest knows its own, the host every guest's.
        let own_sat_out = script.as_deref().and_then(|s| s.rt.as_ref()).map_or(0, |rt| rt.game.player.quest_sync.mask());
        let sharing = |id: Option<u8>| -> String {
            let Some(p) = progress.as_deref() else { return String::new() };
            let (on, sat_out) = match id {
                None => (p.joint_on, own_sat_out),
                Some(id) => (p.joint_peers.get(&id).map(|(_, on)| *on), p.joint_sat_out.get(&id).copied().unwrap_or(0)),
            };
            sharing_label(on, sat_out)
        };
        players.push(if coop.is_host() { format!("{}{}", coop.name, tr(" (host, you)")) } else { format!("{}{}{}", coop.name, tr(" (you)"), sharing(None)) });
        // The host's line per guest says how it is connected and its ping
        // (docs/design/coop-networking.md §10).
        let paths = if coop.is_host() { coop.link.as_ref().map(Link::paths).unwrap_or_default() } else { Vec::new() };
        for (&id, p) in &coop.peers {
            let n = label(id, &p.name);
            // The host is player 0: marked on a guest's list.
            let n = if id == 0 && coop.is_guest() && n != tr("The host") { format!("{n}{}", tr(" (host)")) } else { n };
            let n = if coop.is_host() { format!("{n}{}", sharing(Some(id))) } else { n };
            let n = match paths.iter().find(|(i, ..)| *i == id) {
                Some((_, addr, rtt)) => format!("{n}{}", path_label(addr.map(nvf_coop::stack::Path::of), *rtt)),
                None => n,
            };
            players.push(if p.lost { format!("{n}{}", tr(" (reconnecting)")) } else { n });
        }
    }
    let mut guests: Vec<(u8, String)> = if coop.is_host() { coop.peers.iter().map(|(&id, p)| (id, label(id, &p.name))).collect() } else { Vec::new() };
    // Test aid: NVF_COOP_TEST_FAKE_GUESTS=<n> lists n made-up guests on the host's page (their
    // lines and Kick / Ban buttons; nothing is connected), to look at a full lobby alone.
    if coop.is_host() {
        let fake = std::env::var("NVF_COOP_TEST_FAKE_GUESTS").ok().and_then(|v| v.trim().parse::<u8>().ok()).unwrap_or(0).min(5);
        for i in 0..fake {
            let name = format!("Guest {}{}", i + 1, path_label(Some(nvf_coop::stack::Path::Direct), Some(std::time::Duration::from_millis(30 + 7 * u64::from(i)))));
            players.push(name.clone());
            guests.push((200 + i, name));
        }
    }
    let asks = if coop.is_host() { coop.asking.clone() } else { Vec::new() };
    let host = coop.is_host();
    state.set_if_neq(LobbyState {
        hosting,
        players,
        joining: coop.joining.clone(),
        guest: coop.is_guest(),
        guests,
        asks,
        public: host && coop.host_options.public,
        locked: host && !coop.host_options.password.is_empty(),
        browse: coop.browse.clone(),
        report_note: coop.report_note.clone(),
        split: split.is_some_and(|s| s.on),
    });
}

/// A guest's connection on the host's lobby list: how it is connected, and the reliable
/// stream's round trip once measured [design: our own words].
fn path_label(path: Option<nvf_coop::stack::Path>, rtt: Option<std::time::Duration>) -> String {
    use nvf_coop::stack::Path;
    let word = path.map(|p| match p {
        Path::Lan => tr("local network"),
        Path::Direct => tr("direct"),
        Path::Relayed => tr("through another player"),
        Path::HostedRelay => tr("through a relay"),
    });
    match (word, rtt) {
        (Some(w), Some(r)) => trf(" ({path}, {ms} ms)", &[("path", &w), ("ms", &r.as_millis())]),
        (Some(w), None) => format!(" ({w})"),
        (None, Some(r)) => trf(" ({ms} ms)", &[("ms", &r.as_millis())]),
        (None, None) => String::new(),
    }
}

/// The host's place for its lobby browser listing, looked up every
/// [`browse::LISTING_EVERY`] seconds while it hosts a listed or locked lobby.
fn track_place(world: &mut World) {
    let now = world.resource::<Time>().elapsed_secs();
    let due = world.get_resource::<Coop>().is_some_and(|c| c.is_host() && browse::listed(&c.host_options) && now - c.place_at >= browse::LISTING_EVERY);
    if !due {
        return;
    }
    let place = browse::place_now(world).unwrap_or_default();
    let mut coop = world.resource_mut::<Coop>();
    coop.place_at = now;
    if coop.place != place {
        info!("co-op: the lobby listing's place: {}", if place.is_empty() { "(none)" } else { &place });
        coop.place = place;
    }
}

/// A load restarts the game (`crate::handoff`): a host hands its lobby to the new run
/// ([`connect::hand_over`]); when the new run fails and this one stays, it hosts again.
/// A join that failed while the lobby screen is not open (a join a load restarted, from
/// the world) says why in the corner, with the join screen's words (#6312).
fn tell_failed_join(mut coop: ResMut<Coop>, screen: Option<Res<nvf_play::lobby::LobbyScreen>>, mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>) {
    if coop.untold_failure.is_none() {
        return;
    }
    let open = screen.is_some_and(|s| s.is_open());
    if let (Some(why), Some(c)) = (coop.failure_to_tell(open), corner.as_mut()) {
        info!("co-op: the join's failure shown in the world: {why}");
        c.push(why.into());
    }
}

fn hand_over_on_load(mut coop: ResMut<Coop>, handoff: Option<Res<crate::handoff::Handoff>>) {
    let Some(h) = handoff else { return };
    let coop = &mut *coop;
    // Split screen's lobby, for this PC only, is not handed over: the new run opens it
    // again itself (`crate::split`) on another port, which player 2's game follows. This
    // run keeps it open until it ends, then goes without a goodbye, so player 2's game
    // waits for the new run (the host lost, then back) instead of taking the lobby for
    // ended and going to its main menu (#7090).
    if coop.local_only() {
        // Set as the load starts (`loading` is told only then), kept until this run is no
        // longer leaving: it ends, or the new run failed and it stays.
        let quiet = h.leaving() && (h.loading() || coop.quiet_on_load);
        if quiet != coop.quiet_on_load {
            coop.quiet_on_load = quiet;
            if let Some(link) = coop.link.as_mut() {
                link.set_quiet(quiet);
            }
            info!("{}", if quiet { "co-op: a load restarts the game: this PC's lobby ends without a goodbye, for the new run to open again" } else { "co-op: the new run did not take over: this PC's lobby says goodbye again when it ends" });
        }
        return;
    }
    if h.leaving() && h.loading() && coop.is_host() && !coop.local_only() && !coop.handed_off {
        connect::hand_over(coop);
    } else if h.leaving() && h.loading() && coop.is_guest() && !coop.handed_off {
        hand_over_join(coop);
    } else if !h.leaving() && coop.handed_off && coop.joined_code.is_some() {
        // The new run did not take over: this one joins again.
        coop.handed_off = false;
        let _ = carried_join();
        let code = coop.joined_code.clone().unwrap_or_default();
        if let Some(resume) = carried_resume() {
            info!("co-op: the new run did not take over: going straight back to the host");
            coop.start_going_back(&code, &resume);
        } else {
            info!("co-op: the new run did not take over: joining {code} again");
            coop.start_joining(&code);
        }
    } else if !h.leaving() && coop.handed_off {
        coop.handed_off = false;
        info!("co-op: the new run did not take over: hosting the lobby again");
        let again = connect::handed_over().and_then(|(_, a)| a);
        coop.start_hosting(coop.port, again);
    }
}

/// A player's quest sharing on the lobby list (docs/design/coop-quest-sync.md §5): sharing,
/// and the questlines sat out (two by name, then how many more, so six players' lines stay
/// on the screen); not sharing; or nothing before it chose [design: our own words].
fn sharing_label(on: Option<bool>, sat_out: u64) -> String {
    match on {
        None => String::new(),
        Some(false) => tr(" (not sharing quests)").into(),
        Some(true) if sat_out == 0 => tr(" (sharing quests)").into(),
        Some(true) => {
            let names = fnv_game::coop_questlines::names(sat_out);
            let shown = names.iter().take(2).map(|n| tr(n)).collect::<Vec<_>>().join(", ");
            let more = if names.len() > 2 { format!(" +{}", names.len() - 2) } else { String::new() };
            trf(" (sharing quests, sitting out {names})", &[("names", &format!("{shown}{more}"))])
        }
    }
}

fn label(id: u8, name: &str) -> String {
    match (id, name.is_empty()) {
        (0, true) => tr("The host").into(),
        (_, true) => trf("Player {n}", &[("n", &(id + 1))]),
        _ => name.to_string(),
    }
}

fn place_of(loc: &Location) -> Place {
    loc.interior.map_or(Place::Exterior(loc.world), Place::Interior)
}

/// The main menu is up: this game has no player in the world yet.
fn at_main_menu(m: Option<&nvf_play::main_menu::MainMenu>) -> bool {
    m.is_some_and(|m| m.open)
}

/// A guest behind a loading screen for longer than this (seconds) is held as out of touch.
const LOADING_CAP: f32 = 120.0;

/// A player in the lobby besides this one.
#[derive(Default)]
struct Peer {
    name: String,
    /// States as they came (seconds of `Time`, state), oldest first.
    samples: VecDeque<(f32, PlayerState)>,
    lost: bool,
    spawned: bool,
    root: Option<Entity>,
    /// The space the puppet was drawn in.
    drawn_in: Option<Place>,
    failed: bool,
    /// The attack counter played up to (None until the first drawable state).
    played_attack: Option<u16>,
    /// Reload counter at the last drawable state in this visit.
    seen_reload: Option<u16>,
    /// The block-hit count played up to (None until the first state).
    blocked: Option<u8>,
    /// Its newest attack as it told it, by its state's count ([`acts`]).
    told: Option<(u16, nvf_coop::acts::Attack)>,
    /// Whether it limps and when it told, once it did ([`acts`]).
    limps: Option<(bool, f32)>,
    /// When its last attack was played (seconds of `Time`).
    attacked_at: Option<f32>,
    /// The drawn gun that started the latest reload and when it started (seconds of `Time`).
    reload_hold: Option<(FormId, f32)>,
    /// Its look, once heard: `Some(None)` for the player record's own (no character
    /// creator look).
    look: Option<Option<Look>>,
    /// Overhead name from the look. Keep the join name for the lobby.
    character: Option<String>,
    /// On the host: its actor in this world ([`stand_ins`]).
    actor: Option<FormId>,
    /// Down, as last seen ([`downed`]); drawn anew (standing) on the next frame.
    down: bool,
    /// Its body is drawn knocked down here (a duel's loser, a push), not dead.
    knocked: bool,
    /// Until when (seconds of `Time`) a knocked-down body is left to get up (its get-up
    /// clip is not cut short by drawing the player standing).
    getup_until: f32,
    redraw: bool,
    /// Since when (seconds of `Time`) its states have been marked as loading, without a
    /// state that is not ([`note_loading`]).
    loading_since: Option<f32>,
    /// It has been behind a loading screen for longer than [`LOADING_CAP`]: held as out of
    /// touch ([`Peer::lost`]) until a state that is not loading comes.
    loading_capped: bool,
    /// Every body of this player in the world is taken away before it is drawn again
    /// ([`Peer::undraw`]).
    purge: bool,
    /// Whether its stand-in was last drawn moving (for the log line when that changes).
    was_moving: bool,
    /// Down: where its puppet's body lies here (pelvis, game space; [`revive`]).
    body: Option<[f32; 3]>,
    /// Revived: its puppet getting up from where the body lay ([`revive`]).
    rising: Option<revive::Rising>,
}

impl Peer {
    /// Play at most one of each new action. With no baseline, only record the counter. `gun`
    /// is the gun drawn now: only one can start a reload, and its pose hold ends with it.
    fn new_actions(&mut self, attacks: u16, reloads: u16, gun: Option<FormId>, now: f32) -> (bool, bool) {
        let attacked = self.played_attack.replace(attacks).is_some_and(|a| attacks != a);
        let reload_changed = self.seen_reload.replace(reloads).is_some_and(|r| reloads != r);
        if attacked {
            self.attacked_at = Some(now);
        }
        self.reload_hold = self.reload_hold.filter(|&(weapon, at)| Some(weapon) == gun && now - at < RELOAD_HOLD);
        if let Some(weapon) = gun.filter(|_| reload_changed) {
            self.reload_hold = Some((weapon, now));
            (attacked, true)
        } else {
            (attacked, false)
        }
    }

    /// The next state's reload counter is only noted: reloads before it are not played.
    fn reset_reload(&mut self) {
        self.seen_reload = None;
        self.reload_hold = None;
    }

    /// The name shown in the world, falling back to the join name until a look names it.
    fn world_name(&self) -> &str {
        self.character.as_deref().unwrap_or(&self.name)
    }

    /// The name messages use for player `id` once its look is known, so players who left the
    /// Username empty are told apart by their characters' names.
    fn shown_name(&self, id: u8) -> String {
        label(id, self.world_name())
    }

    fn update_stand_in_name(&self, current: &mut String) {
        let name = self.world_name();
        if !name.is_empty() && current.as_str() != name {
            *current = name.to_owned();
        }
    }

    /// The reference its puppet is drawn with: its actor's on the host, else
    /// [`PUPPET_REF`] + its id.
    fn reference(&self, id: u8) -> u32 {
        self.actor.map_or(PUPPET_REF + id as u32, |r| r.0)
    }

    /// The references its bodies can have: its puppet's, and its actor's on the host.
    fn references(&self, id: u8) -> impl Iterator<Item = u32> {
        std::iter::once(PUPPET_REF + id as u32).chain(self.actor.map(|r| r.0))
    }

    /// Take its body away, to be drawn anew. Not only the root it knows: a body spawned
    /// in the frames before its root is found (or one left lying when it got up) would
    /// stay behind, frozen where it was; [`draw`] takes every body of its references away
    /// first ([`Peer::purge`]).
    fn undraw(&mut self) {
        self.reset_reload();
        self.root = None;
        self.spawned = false;
        self.drawn_in = None;
        self.purge = true;
    }

    /// The body this player may have in the world now: `Some(Some(root))`, its puppet's
    /// alone; `Some(None)`, none at all (not drawn: every body of its references is a
    /// stray); `None` while its puppet was spawned and its body is not found yet (left to
    /// [`draw`]: the body cannot be told yet).
    fn kept_body(&self) -> Option<Option<Entity>> {
        match (self.root, self.spawned) {
            (Some(e), _) => Some(Some(e)),
            (None, false) => Some(None),
            (None, true) => None,
        }
    }

    /// The newest state, when it has one.
    fn newest(&self) -> Option<PlayerState> {
        self.samples.back().map(|&(_, s)| s)
    }

    /// The pose to draw at `t`: blended between the states either side of it. Moving:
    /// its legs walk or run ([`Peer::motion`]).
    fn pose(&self, t: f32) -> Option<(Place, [f32; 3], f32, bool)> {
        let (place, feet, yaw) = self.drawn_at(t)?;
        Some((place, feet, yaw, self.motion(t).is_some()))
    }

    /// Where the stand-in is drawn at `t` (place, feet, yaw): blended between the states
    /// either side of it; before the first state, the first; past the newest (none newer
    /// came yet), the newest; across a change of place, the new place's.
    fn drawn_at(&self, t: f32) -> Option<(Place, [f32; 3], f32)> {
        let last = self.samples.back()?.1;
        let i = self.samples.iter().position(|(at, _)| *at > t);
        let (a, b, f) = match i {
            None => return Some((last.place, last.feet, last.yaw)),
            Some(0) => {
                let s = self.samples[0].1;
                return Some((s.place, s.feet, s.yaw));
            }
            Some(i) => {
                let (ta, a) = self.samples[i - 1];
                let (tb, b) = self.samples[i];
                (a, b, ((t - ta) / (tb - ta).max(1e-4)).clamp(0.0, 1.0))
            }
        };
        if a.place != b.place {
            return Some((b.place, b.feet, b.yaw));
        }
        let feet = std::array::from_fn(|k| a.feet[k] + (b.feet[k] - a.feet[k]) * f);
        let turn = (b.yaw - a.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        Some((b.place, feet, a.yaw + turn * f))
    }

    /// The velocity its legs take at `t` (game units a second, level: x east, y north),
    /// `None` while it stands: how far its drawn feet went over the [`MOTION_WINDOW`] up to
    /// `t`, moving at more than [`MOVING_SPEED`].
    ///
    /// Not the step between the two states either side of `t`, nor the drawn step of one
    /// frame (#5532: on the host the guest's stand-in slid with its legs standing). The
    /// states are stamped when they arrive: online, one comes late and the next with it,
    /// or none comes for longer than [`DELAY`] and the pose holds on the newest; judged
    /// pair by pair or frame by frame, the speed fell to nothing and jumped back, so the
    /// legs were told to stand and to walk in turn and never played their walk
    /// [hypothesis: the reports' logs name walk clips chosen for the stand-in, yet its
    /// feet did not move]. Over a window a late state slows the legs a little and a
    /// stop stills them within the window; a player standing still, who shifts a unit or
    /// two between states (a slope, the body settling), stays under [`MOVING_SPEED`].
    fn motion(&self, t: f32) -> Option<[f32; 2]> {
        if self.lost {
            return None;
        }
        let (place, to, _) = self.drawn_at(t)?;
        let (was, from, _) = self.drawn_at(t - MOTION_WINDOW)?;
        if place != was {
            return None;
        }
        let v = [(to[0] - from[0]) / MOTION_WINDOW, (to[1] - from[1]) / MOTION_WINDOW];
        let speed = v[0].hypot(v[1]);
        // Put somewhere rather than walked there: no step of its gait (`nav::JUMP_STEP`).
        (speed > MOVING_SPEED && speed * MOTION_WINDOW <= crate::nav::JUMP_STEP).then_some(v)
    }
}

/// One other player as the maps, the revive and the name tags see it, in `here`.
fn mate_of(id: u8, p: &Peer, here: Place) -> Option<Mate> {
    let s = p.newest()?;
    Some(Mate {
        id,
        name: p.shown_name(id),
        reference: p.reference(id),
        here: s.place == here && !s.loading(),
        feet: s.feet,
        yaw: s.yaw,
        down: s.has(flag::DOWN),
        body: p.body.filter(|_| s.has(flag::DOWN)),
        lost: p.lost,
        interior: matches!(s.place, Place::Interior(_)).then(|| space_of(s.place)),
        world: if let Place::Exterior(w) = s.place { w } else { 0 },
        loading: s.loading(),
        combat: s.more & net::more_flag::COMBAT != 0,
        no_travel: s.more & net::more_flag::NO_TRAVEL != 0,
    })
}

impl Peer {
    /// Where the guest's feet are at `now` for the host's hits and collisions, apart from
    /// where its puppet is drawn (`pose`, [`DELAY`] behind): its newest state carried on by
    /// its velocity (from the two newest states, level only) for the time since the state
    /// came, at most [`HIT_LEAD_MAX`]. The drawn puppet is smoothed behind the guest, and a
    /// hit volume left there met a runner 35 to 60 units behind where it was.
    fn hit_feet(&self, now: f32, place: Place) -> Option<[f32; 3]> {
        let &(tn, newest) = self.samples.back()?;
        // The newest state may already be in the next place while the stand-in is still in the
        // delayed one: then it is left where it is drawn.
        if newest.place != place {
            return None;
        }
        // The latest earlier state at least a gap before the newest.
        let before = self.samples.iter().rev().skip(1).find(|(t, _)| tn - *t >= MIN_GAP);
        let Some(&(tp, prev)) = before else { return Some(newest.feet) };
        let gap = tn - tp;
        let step = (0..3).map(|k| (newest.feet[k] - prev.feet[k]).powi(2)).sum::<f32>().sqrt();
        if prev.place != newest.place || gap > HIT_LEAD_GAP_MAX || step > HIT_LEAD_TELEPORT || newest.has(flag::DOWN) || self.lost {
            return Some(newest.feet);
        }
        let mut vel = [(newest.feet[0] - prev.feet[0]) / gap, (newest.feet[1] - prev.feet[1]) / gap];
        let speed = vel[0].hypot(vel[1]);
        if speed > HIT_LEAD_SPEED_MAX {
            vel = vel.map(|v| v * HIT_LEAD_SPEED_MAX / speed);
        }
        let ahead = (now - tn).clamp(0.0, HIT_LEAD_MAX);
        Some([newest.feet[0] + vel[0] * ahead, newest.feet[1] + vel[1] * ahead, newest.feet[2]])
    }
}

/// The most the host carries a guest's hit position on from its newest state (seconds)
/// [design: the drawn puppet is [`DELAY`] behind, a state is up to a send interval old and
/// the state took a one-way trip; a longer guess overshoots a stop].
const HIT_LEAD_MAX: f32 = 0.15;

/// The fastest the carried-on position moves (units a second) [design: above a sprint, so a
/// glitched pair of states cannot throw the hit position across the cell].
const HIT_LEAD_SPEED_MAX: f32 = 450.0;

/// A step between the two states longer than this (units) in one place is a teleport, not
/// a run: nothing is carried on from it [design: a sprint over the longest gap, 0.5 s, is
/// 225 units].
const HIT_LEAD_TELEPORT: f32 = 300.0;

/// States further apart than this (seconds) give no velocity [design: a stall, not a run].
const HIT_LEAD_GAP_MAX: f32 = 0.5;

/// The speed (units a second) from which a player between two states counts as moving.
const MOVING_SPEED: f32 = 45.0;

/// The shortest gap between two states a speed is judged over: a hitch can land two
/// states a frame apart, and a settle of a fraction of a unit over it would read as a run
/// (about half a send interval).
const MIN_GAP: f32 = 0.025;

/// The time (seconds) over which a stand-in's leg speed is judged ([`Peer::motion`])
/// [design: four send intervals ([`net::SEND_HZ`]), so one late or bunched state moves
/// it by a quarter at most; about the locomotion's own gait smoothing, so a stop stills
/// the legs as soon as a stop of the guest's own body would].
const MOTION_WINDOW: f32 = 0.2;

/// The other players for the crosshair's revive and the downed screen
/// (`nvf_play::coop_mates`): empty outside co-op.
fn social_mates(coop: Res<Coop>, loc: Option<Res<Location>>, mates: Option<ResMut<SocialMates>>) {
    let Some(mut mates) = mates else { return };
    let want = match (coop.link.as_ref(), loc.as_deref()) {
        (Some(link), Some(loc)) => {
            let here = place_of(loc);
            SocialMates {
                me: link.id(),
                interior: loc.interior.is_some(),
                mates: coop
                    .peers
                    .iter()
                    .filter_map(|(&id, p)| mate_of(id, p, here))
                    .collect(),
            }
        }
        _ => SocialMates::default(),
    };
    if *mates != want {
        *mates = want;
    }
}

/// What [`send`] reads of this player besides its place.
#[derive(bevy::ecs::system::SystemParam)]
struct Doing<'w> {
    p2: Option<Res<'w, nvf_play::split_screen::PlayerTwo>>,
    control: Option<Res<'w, nvf_play::control::PlayerControl>>,
    anim: Option<Res<'w, nvf_play::combat::WeaponAnim>>,
    combat: Option<Res<'w, nvf_play::combat::Combat>>,
    zoom: Option<Res<'w, nvf_play::aim_zoom::AimZoom>>,
    phys: Option<Res<'w, nvf_play::phys::PhysState>>,
    actor_world: Option<Res<'w, ActorWorld>>,
    sim: Option<Res<'w, nvf_play::sim::SimState>>,
    script: Option<Res<'w, nvf_play::script::ScriptState>>,
    flashlight: Option<Res<'w, nvf_play::flashlight::Flashlight>>,
    /// The flashlight's rows (Tweaks > Flashlight): the others light it as this game does.
    flashlight_look: Option<Res<'w, crate::flashlight::FlashlightLook>>,
    /// The furniture holding the player (`nvf_play::furniture`).
    seat: Option<Res<'w, nvf_play::furniture::PlayerSeat>>,
    knockdown: Option<Res<'w, crate::player_knockdown::PlayerKnockdown>>,
    /// This player's limbs: the others' copies of it limp on a crippled leg.
    limbs: Option<Res<'w, nvf_play::combat::PlayerLimbs>>,
    time: Option<Res<'w, Time>>,
    /// Whether the pause menu is open, and the views that are not menus.
    paused: Option<Res<'w, nvf_play::pause::Paused>>,
    free_cam: Option<Res<'w, nvf_play::free_cam::FreeCam>>,
    photo: Option<Res<'w, nvf_play::photo_mode::PhotoMode>>,
    /// This player's Pip-Boy: up or not goes out in its state (the others raise its puppet's arm).
    pipboy: Option<Res<'w, nvf_play::pipboy::PipBoy>>,
    /// The emote this player plays (`emote_play`).
    emote: Option<Res<'w, crate::emote_play::LocalEmote>>,
    /// The battle music's test, for [`net::more_flag::COMBAT`].
    cues: Option<Res<'w, nvf_play::music::MusicCues>>,
}

/// This player is in a menu, the pause menu or a conversation (not photo mode or the free
/// camera, which never stop the shared world): [`nvf_play::coop_hold::in_menu`].
fn local_in_menu(doing: &Doing, state: Option<PlayState>) -> bool {
    let view_only = doing.free_cam.as_deref().is_some_and(|f| f.holds_world()) || doing.photo.as_deref().is_some_and(|p| p.on);
    nvf_play::coop_hold::in_menu(doing.paused.as_deref().is_some_and(|p| p.0), state.unwrap_or(PlayState::Playing), view_only)
}

/// What the other players are doing, for the shared world's pause (`nvf_play::coop_hold`):
/// each present player's last state says whether it is in a menu. Before the scripts, so the
/// frame's game time and clocks follow it.
fn hold_from_peers(coop: Res<Coop>, state: Option<Res<State<PlayState>>>, doing: Doing, mut hold: ResMut<nvf_play::coop_hold::CoopHold>, mut last: Local<nvf_play::coop_hold::CoopHold>) {
    let others: Vec<bool> = if coop.link.is_some() {
        coop.peers.values().filter(|p| !p.lost).filter_map(|p| p.samples.back()).map(|(_, s)| s.more & net::more_flag::IN_MENU != 0).collect()
    } else {
        Vec::new()
    };
    let now = nvf_play::coop_hold::CoopHold::of(&others, local_in_menu(&doing, state.as_deref().map(|s| *s.get())));
    if now != *hold {
        *hold = now;
    }
    if now != *last {
        info!("co-op: pause state: {} other player(s) present, {} in play, this player {} a menu: the world {}", others.len(), others.iter().filter(|m| !**m).count(), if now.me_in_menu { "in" } else { "not in" }, if now.all_paused() { "is paused for all" } else { "runs" });
        *last = now;
    }
}

/// This player's state, for the others: where it is, what it holds and wears, what it
/// does, and its look.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn send(coop: Res<Coop>, player: Option<Res<Player>>, loc: Option<Res<Location>>, state: Option<Res<State<PlayState>>>, loading: Option<Res<Loading>>, main_menu: Option<Res<nvf_play::main_menu::MainMenu>>, doing: Doing, (mut was_lying, mut was_loading, mut last, mut limp): (Local<bool>, Local<bool>, Local<Option<PlayerState>>, Local<acts::OwnLimp>)) {
    // No link (none yet, or the session ended): no state of an earlier session is kept to send.
    if coop.link.is_none() {
        *last = None;
        *was_loading = false;
    }
    let (Some(link), Some(player), Some(loc)) = (coop.link.as_ref(), player, loc) else { return };
    // At the main menu there is no player in the world yet.
    if at_main_menu(main_menu.as_deref()) {
        return;
    }
    // Behind a loading screen the place is the one being left: the last state sent goes on,
    // marked as loading, so the others' copies of this player leave that place at once
    // (a fast travel's trip, a door's) and do not stand there while the load lasts.
    let in_state = state.as_ref().is_some_and(|s| *s.get() == PlayState::Loading);
    if in_state || loading.as_deref().is_some_and(|l| l.travelling() && last.is_some()) {
        if let Some(mut s) = last.take() {
            if !s.loading() {
                info!("co-op: sent: this player is behind a loading screen ({})", if in_state { "state" } else { "trip" });
            }
            s.more |= net::more_flag::LOADING;
            link.set_state(s);
            *last = Some(s);
        }
        if in_state || last.is_some() {
            *was_loading = !link.is_host();
            return;
        }
    }
    let mut s = PlayerState::at(place_of(&loc), player.feet, player.heading);
    s.pitch = player.pitch;
    // The emote this player plays, for its puppet in the others' games (`emote_play`).
    if let Some(e) = doing.emote.as_deref() {
        s.emote = e.state;
    }
    let control = doing.control.as_deref();
    let out = control.is_some_and(|c| c.weapon_out);
    let held = out && control.is_some_and(|c| c.aiming);
    // Block held with fists or a melee weapon ready is a block, not an aim: the others draw its
    // block idle and the host's NPCs' blows meet its guard (`Combat::player_blocks`).
    let ready = doing.anim.as_deref().is_some_and(|a| a.ready);
    let block_held = held && doing.combat.as_deref().is_some_and(|c| c.player_blocks(true, true));
    let blocking = held && doing.combat.as_deref().is_some_and(|c| c.player_blocks(true, ready));
    let aiming = held && !block_held;
    let mut flags = 0;
    flags |= if out { flag::DRAWN } else { 0 };
    flags |= if aiming { flag::AIMING } else { 0 };
    flags |= if control.is_some_and(|c| c.sneak) { flag::SNEAKING } else { 0 };
    flags |= if doing.phys.as_ref().and_then(|p| p.player.as_ref()).is_some_and(|c| !c.grounded) { flag::AIR } else { 0 };
    let sights = match (doing.combat.as_deref(), doing.anim.as_deref()) {
        (Some(c), Some(a)) => c.player_sights_up(a, aiming),
        _ => false,
    } || doing.zoom.as_ref().is_some_and(|z| z.aimed);
    flags |= if sights && out { flag::SIGHTS } else { 0 };
    flags |= if doing.script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(FormId::PLAYER_REF)) { flag::DOWN } else { 0 };
    let lying = doing.knockdown.as_ref().is_some_and(|k| k.lying());
    flags |= if lying { flag::LYING } else { 0 };
    if lying != *was_lying {
        *was_lying = lying;
        // The others' copies of this player get up when this ends (`revive::bodies`).
        info!("co-op: sent: this player's body {}", if lying { "lies" } else { "gets up" });
    }
    let light = doing.flashlight.as_deref().is_some_and(|f| f.on);
    if light {
        flags |= flag::LIGHT;
        s.light = doing.flashlight_look.as_deref().copied().unwrap_or_default().wire(nvf_play::interface::pipboy_rgb());
    }
    s.flags = flags;
    s.pipboy = if doing.pipboy.as_deref().is_some_and(|p| p.open()) { PIPBOY_UP } else { 0 };
    if doing.phys.as_ref().and_then(|p| p.player.as_ref()).is_some_and(|c| c.swimming) {
        s.more |= net::more_flag::SWIMMING;
    }
    // What stops the others travelling to this player (their map heads): a fight, a
    // conversation, or fast travel turned off by a script.
    if state.as_ref().is_some_and(|s| *s.get() == PlayState::Dialogue) {
        s.more |= net::more_flag::NO_TRAVEL;
    }
    if doing.cues.as_deref().is_some_and(|c| c.combat) {
        s.more |= net::more_flag::COMBAT;
    }
    if doing.script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.player.fast_travel.travel_disabled) {
        s.more |= net::more_flag::NO_TRAVEL;
    }
    if local_in_menu(&doing, state.as_deref().map(|s| *s.get())) {
        s.more |= net::more_flag::IN_MENU;
    }
    if blocking {
        s.more |= net::more_flag::BLOCKING;
    }
    // The blows this player's block took (the host's own; a guest's are the host's count).
    s.blocks = doing.combat.as_deref().map_or(0, |c| c.coop_guards.player_hits);
    // Whether this player has Meltdown: the host's stand-in for it holds no perks, so the host asks the state.
    if doing.script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.holds_entry_point(FormId::PLAYER_REF, fnv_game::perks::HAS_MELTDOWN)) {
        s.more |= net::more_flag::MELTDOWN;
    }
    let worn = match (doing.actor_world.as_deref(), doing.sim.as_deref()) {
        (Some(w), Some(sim)) => Equipment::of(w, Some(&sim.world), FormId::PLAYER_REF.0),
        _ => None,
    };
    let weapon = doing.combat.as_ref().and_then(|c| c.player_weapon()).or(worn.as_ref().and_then(|e| e.weapon));
    s.weapon = weapon.map_or(0, |w| w.0);
    for (slot, w) in s.worn.iter_mut().zip(worn.iter().flat_map(|e| e.worn.iter())) {
        *slot = w.0;
        s.worn_len += 1;
    }
    // Getting off is sent as off: the others' puppet starts its getting-off clip with this
    // player's, not once it has ended [observed: buckallobill, in game, FNV 1.4.0.525: 3.4 s
    // late on both screens otherwise].
    s.furniture = doing.seat.as_deref().filter(|seat| !seat.getting_off).and_then(|seat| seat.on).unwrap_or(0);
    if let Some(a) = doing.anim.as_deref() {
        s.attacks = a.attacks as u16;
        s.reloads = a.reloads as u16;
        s.attack_kind = attack_kind(a.swing.as_deref());
        // Which swing it is goes ahead of the state that counts it.
        if let Some(stem) = a.swing.as_deref().filter(|_| s.attack_kind == attack::SWING && last.is_some_and(|l| l.attacks != s.attacks)) {
            link.send_own_act(s.attacks, nvf_coop::acts::What::Attack(nvf_coop::acts::Attack { kind: attack::SWING, swing: acts::swing_of(stem), turn: 0 }));
        }
    }
    if let Some((count, what)) = limp.due(doing.limbs.as_deref(), doing.time.as_deref().map_or(0.0, Time::elapsed_secs)) {
        link.send_own_act(count, what);
    }
    link.set_state(s);
    *last = Some(s);
    if std::mem::take(&mut *was_loading) && !link.is_host() {
        // A short trip can end in the same cell. Ask for its NPCs again too.
        for item in nvf_coop::repl::pack_effects(&[nvf_coop::repl::Effect::Sync { serial: 0, done: false }], 1000) {
            let _ = link.send_reliable(None, item);
        }
    }
    // The link sends it again only when it changes (and now and then).
    let rt = doing.script.as_deref().and_then(|s| s.rt.as_ref());
    let look = rt.and_then(|rt| rt.game.player.look.as_ref());
    let character = rt.and_then(|rt| rt.game.player.name.as_deref()).unwrap_or_default();
    let custom = nvf_coop::prefs::username_set();
    let name = overhead_name(custom.as_deref(), character, doing.p2.is_some());
    link.set_look(encode_look(look, name));
}

fn overhead_name<'a>(custom: Option<&'a str>, character: &'a str, player_two: bool) -> &'a str {
    if player_two { character } else { custom.unwrap_or(character) }
}

/// A look as it goes over the link: 0 for the player record's own; else 1, the race, sex,
/// hair (0 for bald), hair colour (a flag and RGB), eyes (0 for the race's), the head
/// parts, and the three FaceGen lists, each list a count and its items. After it the
/// character's name: its length and its UTF-8 bytes (at most [`NAME_MAX`]; 0 for none).
pub fn encode_look(look: Option<&Look>, name: &str) -> Vec<u8> {
    let mut b = look_only(look);
    let mut end = name.len().min(NAME_MAX);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    b.push(end as u8);
    b.extend_from_slice(&name.as_bytes()[..end]);
    b
}

/// The longest character name sent (bytes) [design: the name menu's names fit].
pub const NAME_MAX: usize = 48;

fn look_only(look: Option<&Look>) -> Vec<u8> {
    let Some(l) = look else { return vec![0] };
    let mut b = vec![1];
    let id = |b: &mut Vec<u8>, f: Option<FormId>| b.extend_from_slice(&f.map_or(0, |f| f.0).to_le_bytes());
    id(&mut b, Some(l.race));
    b.push(l.female as u8);
    id(&mut b, l.hair);
    match l.hair_color {
        Some(c) => b.extend_from_slice(&[1, c[0], c[1], c[2]]),
        None => b.extend_from_slice(&[0, 0, 0, 0]),
    }
    id(&mut b, l.eyes);
    let parts = &l.head_parts[..l.head_parts.len().min(16)];
    b.push(parts.len() as u8);
    for p in parts {
        id(&mut b, Some(*p));
    }
    for list in [&l.fggs, &l.fgga, &l.fgts] {
        let list = &list[..list.len().min(64)];
        b.push(list.len() as u8);
        for v in list {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    b
}

/// [`encode_look`] read back: the look and the name (empty for none, and from a game that
/// sent no name); None for one that is not a look. Anything after the name (a later
/// game's additions) is left unread.
pub fn decode_look(b: &[u8]) -> Option<(Option<Look>, String)> {
    let mut rd = Reader(b.get(1..)?);
    let look = match *b.first()? {
        0 => None,
        1 => Some(read_look(&mut rd)?),
        _ => return None,
    };
    if rd.0.is_empty() {
        return Some((look, String::new()));
    }
    let n = rd.u8()? as usize;
    let s = rd.0.get(..n)?;
    Some((look, String::from_utf8_lossy(s).into_owned()))
}

fn read_look(rd: &mut Reader) -> Option<Look> {
    let race = FormId(rd.u32()?);
    let female = rd.u8()? != 0;
    let hair = Some(rd.u32()?).filter(|&h| h != 0).map(FormId);
    let c = [rd.u8()?, rd.u8()?, rd.u8()?, rd.u8()?];
    let hair_color = (c[0] != 0).then_some([c[1], c[2], c[3]]);
    let eyes = Some(rd.u32()?).filter(|&e| e != 0).map(FormId);
    let n = rd.u8()? as usize;
    let head_parts = (0..n).map(|_| rd.u32().map(FormId)).collect::<Option<Vec<_>>>()?;
    let list = |rd: &mut Reader| -> Option<Vec<f32>> {
        let n = rd.u8()? as usize;
        (0..n).map(|_| rd.u32().map(f32::from_bits)).collect()
    };
    let (fggs, fgga, fgts) = (list(rd)?, list(rd)?, list(rd)?);
    Some(Look { race, female, hair, hair_color, eyes, head_parts, fggs, fgga, fgts })
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let (&v, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(v)
    }

    fn u32(&mut self) -> Option<u32> {
        let v = u32::from_le_bytes(self.0.get(..4)?.try_into().ok()?);
        self.0 = &self.0[4..];
        Some(v)
    }
}

/// What the newest attack was, from the melee swing's clip stem (`attackleft_b`,
/// `attackforwardpower`; none for a shot).
fn attack_kind(swing: Option<&str>) -> u8 {
    let Some(stem) = swing.map(str::to_ascii_lowercase) else { return attack::SHOT };
    if !stem.contains("power") {
        return attack::SWING;
    }
    if stem.contains("forward") {
        attack::POWER_FORWARD
    } else if stem.contains("back") {
        attack::POWER_BACK
    } else if stem.contains("left") {
        attack::POWER_LEFT
    } else if stem.contains("right") {
        attack::POWER_RIGHT
    } else {
        attack::POWER
    }
}

/// A weapon swung rather than fired (fists when none).
fn is_melee(world: Option<&ActorWorld>, weapon: Option<FormId>) -> bool {
    let Some(w) = weapon else { return true };
    let kind = world.and_then(|wd| wd.actors.weapons.get(&w)).and_then(|w| w.anim_type.as_deref()).and_then(AnimType::from_name);
    matches!(kind, Some(AnimType::HandToHand | AnimType::Melee1 | AnimType::Melee2))
}

/// A hit as the combat code has it, as the link carries it.
fn hit_view(h: &RelayedHit) -> HitView {
    HitView {
        target: h.target.0,
        dealt: h.dealt,
        weapon: h.weapon.map_or(0, |w| w.0),
        location: h.location,
        critical: h.critical,
        power: h.power,
        limb: h.limb.map(|l| LimbView { condition: l.condition, health_percent: l.health_percent, damage: l.damage, points: l.points }),
        flags: if h.more.sneak_attack { hit_flag::SNEAK } else { 0 },
        ammo: h.more.ammo.map_or(0, |a| a.0),
        blast: h.more.blast.map_or(0, |b| b.0),
        poison: h.more.poison.map_or(0, |p| p.0),
        // Both or neither: a point alone gives no push, a way alone no place on the body.
        at: h.more.hit_pos.zip(h.more.hit_dir.and_then(fnv_game::combat::unit_hit_dir)).map(|(point, dir)| HitAt { point, dir }),
    }
}

/// [`hit_view`] back.
fn relayed_hit(h: &HitView) -> RelayedHit {
    RelayedHit {
        target: FormId(h.target),
        dealt: h.dealt,
        weapon: Some(h.weapon).filter(|&w| w != 0).map(FormId),
        location: h.location,
        critical: h.critical,
        power: h.power,
        limb: h.limb.map(|l| fnv_game::combat::LimbHit { condition: l.condition, health_percent: l.health_percent, damage: l.damage, points: l.points }),
        more: HitMore {
            ammo: Some(h.ammo).filter(|&a| a != 0).map(FormId),
            blast: Some(h.blast).filter(|&b| b != 0).map(FormId),
            poison: Some(h.poison).filter(|&p| p != 0).map(FormId),
            sneak_attack: h.flags & hit_flag::SNEAK != 0,
            hit_pos: h.at.map(|at| at.point),
            hit_dir: h.at.map(|at| at.dir),
        },
    }
}

/// A guest's hit as the host applies it: the limb takes no more than `cap` (the guest's
/// number is taken only so far; `checks::limb_cap`). Condition points are not a share of
/// the damage.
fn clamp_limb(mut h: RelayedHit, cap: f64) -> RelayedHit {
    if let Some(l) = h.limb.as_mut().filter(|l| !l.points) {
        l.damage = l.damage.clamp(0.0, cap);
    }
    h
}

/// Guest `id` as the host's checks take it: where its newest state put it.
/// None while it is behind a loading screen (the place it was last seen in is not where it
/// is: the checks refuse its world actions as from an absent guest).
fn guest_at(coop: &Coop, id: u8) -> Option<checks::Guest> {
    let s = coop.peers.get(&id)?.newest().filter(|s| !s.loading())?;
    Some(checks::Guest { space: space_of(s.place), feet: s.feet })
}

/// A state came from `p`: `loading` is its loading mark. A player marked as loading for
/// longer than [`LOADING_CAP`] is held as out of touch; its first state without the mark
/// brings it back (a loss the link reported is the link's to end, [`Event::Back`]).
fn note_loading(p: &mut Peer, loading: bool, now: f32) {
    if loading {
        let since = *p.loading_since.get_or_insert(now);
        if now - since > LOADING_CAP {
            p.loading_capped = true;
            p.lost = true;
        }
    } else {
        p.loading_since = None;
        if std::mem::take(&mut p.loading_capped) {
            p.lost = false;
        }
    }
}

/// A place as the network names a space (`NpcState::space`): the cell indoors, the
/// worldspace outdoors.
fn space_of(place: Place) -> u32 {
    match place {
        Place::Interior(c) | Place::Exterior(c) => c,
    }
}

/// The host's log line for a guest's hit it refused: who, what it was said to hit and with
/// what, the damage and why, and that the guest's own game has already shown the hit (the
/// wire has no reply to tell it, so nothing on the guest says it did not count).
fn refused_hit_line(id: u8, hit: &net::HitView, why: &str) -> String {
    format!("co-op: HIT REFUSED: player {}'s hit on {:08X} (weapon {:08X}, {:.1} damage) was not applied: {why}; the guest saw it land", id + 1, hit.target, hit.weapon, hit.dealt)
}

/// A guest's message the host's checks refused (module notes of [`checks`]): counted,
/// and logged at most once a second per reason.
fn refused(coop: &mut Coop, id: u8, why: &'static str, now: f32) {
    refused_by(&mut coop.checks, id, why, now);
}

/// The answer a revive's reviver hears for a refusal (`checks::revive`'s reasons).
fn revive_answer_of(why: &str) -> u8 {
    match why {
        checks::why::REVIVE_UP => net::revive_answer::NOT_DOWN,
        checks::why::REVIVE_REACH => net::revive_answer::REACH,
        _ => net::revive_answer::NO_STATE,
    }
}

/// A guest's hit the host refused: counted as [`refused`] does, and logged as a HIT REFUSED
/// warning through the same once-a-second gate per reason (in place of the general line).
fn refused_hit(coop: &mut Coop, id: u8, hit: &net::HitView, why: &'static str, now: f32) {
    coop.checks.bad.push(id);
    if coop.checks.refuse(why, now) {
        warn!("{} ({} refused in all)", refused_hit_line(id, hit, why), coop.checks.total());
    }
}

/// [`refused`] with only the checks' record at hand (`replication`). The guest is marked
/// on the link for it at the frame's end ([`note_bad`]).
fn refused_by(checks: &mut checks::HostChecks, id: u8, why: &'static str, now: f32) {
    checks.bad.push(id);
    if checks.refuse(why, now) {
        warn!("co-op check: player {}'s message dropped: {why} ({} refused in all)", id + 1, checks.total());
    }
}

/// The guests whose messages the checks refused are marked on the link
/// (`Link::note_bad`), which keeps their tally.
pub(super) fn note_bad(coop: &mut Coop) {
    let bad = std::mem::take(&mut coop.checks.bad);
    if let Some(link) = coop.link.as_mut() {
        for id in bad {
            link.note_bad(id);
        }
    }
}

/// What the link heard: who joined, left, came back; the others' states and looks; the
/// host's world for a guest, and a guest's acts in it for the host, checked first.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn take_events(
    mut commands: Commands,
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    mut fighters: ResMut<Fighters>,
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
    actor_world: Option<Res<ActorWorld>>,
    mut remote_hits: MessageWriter<RemoteHit>,
    (mut sim, mut script, combat, phys): (Option<ResMut<nvf_play::sim::SimState>>, Option<ResMut<nvf_play::script::ScriptState>>, Option<Res<nvf_play::combat::Combat>>, Option<Res<nvf_play::phys::PhysState>>),
    mut opened: MessageReader<LockOpened>,
    (solo, mut knock, creator, player): (Option<Res<nvf_play::save::SoloBase>>, Option<ResMut<crate::player_knockdown::PlayerKnockdown>>, Option<Res<nvf_play::creator::CreatorData>>, Option<Res<Player>>),
    loc: Option<Res<Location>>,
) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    // The host: Hellos turned away without the lobby's secret since the last look.
    if coop.is_host() && now - coop.hello_drops.1 >= DROPS_EVERY {
        let total = coop.link.as_ref().map_or(0, |l| hello_secret_drops(&l.guard_stats()));
        if total > coop.hello_drops.0 {
            info!("co-op: turned away {} Hello(s) without the lobby's secret", total - coop.hello_drops.0);
        }
        coop.hello_drops = (total, now);
    }
    let Some(link) = coop.link.as_ref() else {
        opened.clear();
        return;
    };
    // What this player unlocked goes to everyone (module notes).
    for o in opened.read() {
        info!("co-op: this player {} {:#010X}: everyone's is unlocked", o.how.word(), o.reference);
        link.send_unlock(o.reference, o.how == OpenedBy::Hacked);
    }
    let mut rt = script.as_deref_mut().and_then(|s| s.rt.as_mut());
    let is_host = link.is_host();
    let mut notes = Vec::new();
    let mut refusal: Option<nvf_coop::join_error::JoinError> = None;
    for e in link.events() {
        if let Some(id) = guest_started_over(&e, is_host) {
            forget_player(&coop.social_open, id);
        }
        match e {
            Event::Welcomed(id) => {
                // Keep this game as the guest's own before the host's world reaches it,
                // and leave the story to the host (`Game::coop_guest`).
                if !is_host {
                    commands.insert_resource(nvf_play::save::KeepSolo);
                    if let Some(rt) = rt.as_deref_mut() {
                        rt.game.coop_guest = true;
                    }
                }
                coop.joining = Joining::Found;
                notes.push(trf("Joined the host's game as player {n}", &[("n", &(id + 1))]));
            }
            Event::Refused => {
                notes.push(tr("The host's game is full").into());
                refusal = Some(nvf_coop::join_error::JoinError::lobby_full());
            }
            Event::Incompatible(reason) => {
                let host_build = coop.link.as_ref().and_then(Link::host_build);
                refusal = Some(nvf_coop::join_error::JoinError::incompatible(
                    reason,
                    host_build.as_deref(),
                    nvf_build::describe(),
                ));
            }
            Event::JoinRejected(err) => {
                refusal = Some(err);
            }
            Event::Restarted { id } => coop.restart_peer(id, &mut fighters),
            Event::Joined { id, name } => {
                let p = coop.peers.entry(id).or_default();
                if !name.is_empty() {
                    p.name = name;
                }
                if is_host {
                    notes.push(trf("{name} joined", &[("name", &label(id, &p.name))]));
                }
            }
            Event::State { id, state } => {
                if coop.state_logged.get(&id).is_none_or(|&t| now - t >= STATE_LOG_EVERY) {
                    coop.state_logged.insert(id, now);
                    info!("co-op: {}", state_line(id, &state));
                }
                if id == 0 {
                    coop.host = Some(state);
                    if coop.host_place.is_none_or(|(p, _)| p != state.place) {
                        coop.host_place = Some((state.place, now));
                    }
                }
                let p = coop.peers.entry(id).or_default();
                if p.newest().is_some_and(|was| was.loading()) != state.loading() {
                    info!("co-op: {} {}", label(id, &p.name), if state.loading() { "is behind a loading screen: its copy leaves this place" } else { "is out of its loading screen" });
                }
                if state.loading() {
                    p.reset_reload();
                }
                note_loading(p, state.loading(), now);
                p.samples.push_back((now, state));
                while p.samples.len() > 16 {
                    p.samples.pop_front();
                }
            }
            Event::Lost(id) => {
                let p = coop.peers.entry(id).or_default();
                p.lost = true;
                // A guest hears of the host's loss as HostLost too: say it once.
                if id != 0 || is_host {
                    notes.push(trf("{name} lost connection, waiting for them", &[("name", &p.shown_name(id))]));
                }
            }
            Event::Back(id) => {
                let p = coop.peers.entry(id).or_default();
                p.lost = false;
                if id != 0 || is_host {
                    notes.push(trf("{name} reconnected", &[("name", &p.shown_name(id))]));
                }
            }
            Event::Named { id, name } => {
                info!("co-op: player {} is {name}", id + 1);
                coop.peers.entry(id).or_default().name = name;
            }
            Event::Look { id, look } => {
                let Some((look, character)) = decode_look(&look) else {
                    warn!("co-op: {} sent a look this game cannot read", label(id, &coop.peers.get(&id).map_or(String::new(), |p| p.name.clone())));
                    continue;
                };
                let reference = coop.peers.get(&id).map_or(PUPPET_REF + id as u32, |p| p.reference(id));
                if let Some(w) = actor_world.as_deref() {
                    if let Ok(mut looks) = w.looks.lock() {
                        match &look {
                            Some(l) => {
                                // Another player's face is no younger than an adult either.
                                let mut a = nvf_play::creator::actor_look(l);
                                if let Some(was) = creator.as_deref().and_then(|c| c.0.adult(&mut a)) {
                                    info!("co-op: player {}'s look read {was:.0} years: drawn at {}", id + 1, fnv_actor::creator::MIN_AGE);
                                }
                                looks.insert(reference, a)
                            }
                            None => looks.remove(&reference),
                        };
                    }
                }
                let p = coop.peers.entry(id).or_default();
                if !character.is_empty() && p.character.as_deref() != Some(character.as_str()) {
                    info!("co-op: {} is called {character}", label(id, &p.name));
                }
                p.character = (!character.is_empty()).then_some(character);
                // The link sends the look again now and then: drawn again only when it changed.
                if p.look.as_ref() != Some(&look) {
                    info!("co-op: {} looks {}", label(id, &p.name), look.as_ref().map_or("as the player record does".to_string(), |l| format!("race {}, {}", l.race, if l.female { "female" } else { "male" })));
                    p.look = Some(look);
                    p.undraw();
                    p.failed = false;
                }
            }
            Event::Left(id) => {
                let reference = coop.peers.get(&id).map_or(PUPPET_REF + id as u32, |p| p.reference(id));
                fighters.set_puppet(reference, None);
                if let Some(w) = actor_world.as_deref() {
                    if let Ok(mut looks) = w.looks.lock() {
                        looks.remove(&reference);
                    }
                }
                if let Some(p) = coop.peers.remove(&id) {
                    if let Some(e) = p.root {
                        commands.entity(e).despawn();
                    }
                    coop.strays.extend(p.references(id));
                    if p.knocked {
                        coop.unknock.extend(p.references(id));
                    }
                    if id != 0 {
                        notes.push(trf("{name} left", &[("name", &p.shown_name(id))]));
                    }
                }
                coop.state_logged.remove(&id);
                coop.checks.forget(id);
                coop.repl.loot.stream_restarted(id);
                coop.progress.checks.left(id);
                if id == 0 {
                    coop.host = None;
                }
            }
            Event::HostLost | Event::HostRestarting | Event::HostBack | Event::HostGone => {
                if matches!(e, Event::HostRestarting) {
                    coop.restart_peer(0, &mut fighters);
                }
                if let Some(n) = coop.host_event(&e) {
                    notes.push(n);
                }
            }
            Event::Kicked { banned } => {
                coop.host = None;
                coop.ended = true;
                let note = connect::kicked_note(banned);
                if coop.joining == Joining::Finding {
                    let kind = if banned {
                        nvf_coop::join_error::RejectKind::Banned
                    } else {
                        nvf_coop::join_error::RejectKind::Declined
                    };
                    refusal = Some(nvf_coop::join_error::JoinError::rejected(kind, note.clone()));
                }
                notes.push(note);
            }
            Event::Npcs(list) => {
                for n in list {
                    let track = coop.npcs.entry(n.reference).or_default();
                    // A state after a pause in the host's (more than three rounds) that
                    // puts it far on: where a guest's copy is then put at once
                    // ([`NpcTrack::pose`]), to tell what the host did meanwhile.
                    if let Some(&(last, was)) = track.samples.back() {
                        let far = (0..3).map(|k| (n.feet[k] - was.feet[k]).powi(2)).sum::<f32>().sqrt();
                        if now - last > NPC_GAP && far > NPC_JUMP {
                            info!("co-op: {:08X} heard again after {:.2} s, {far:.0} units from its last state", n.reference, now - last);
                        } else if far > NPC_JUMP && far > NPC_JUMP_SPEED / 2.0 * (now - last).max(1e-3) {
                            info!("co-op: {:08X} heard {far:.0} units on from its last state in {:.2} s", n.reference, now - last);
                        }
                    }
                    track.heard(now, n);
                    if traced(n.reference) {
                        let at = track.samples.back().map_or(now, |(at, _)| *at);
                        info!("co-op trace: {:08X} heard at {now:.3} as {at:.3}: ({:.0}, {:.0}, {:.0}) flags {}", n.reference, n.feet[0], n.feet[1], n.feet[2], n.flags);
                    }
                }
            }
            // A guest's hit on the host's world: checked there, then applied as its
            // actor's (module notes).
            Event::Hit { id, hit, .. } if is_host => {
                let mut h = relayed_hit(&hit);
                let by = coop.peers.get(&id).and_then(|p| p.actor).unwrap_or(FormId::PLAYER_REF);
                // A guest draws the other players as puppets (`PUPPET_REF` + their id)
                // and its hits on them name the puppet: here it is the player itself,
                // the host's player or that guest's actor.
                if is_puppet(h.target.0) {
                    let whose = (h.target.0 - PUPPET_REF) as u8;
                    match if whose == 0 { Some(FormId::PLAYER_REF) } else { coop.peers.get(&whose).and_then(|p| p.actor) } {
                        Some(t) if whose != id => h.target = t,
                        _ => {
                            info!("co-op: player {}'s hit on puppet {} dropped: no such player here", id + 1, h.target);
                            continue;
                        }
                    }
                }
                // The guest's presentation does not decide what the host accepts.
                let on_player = h.target == FormId::PLAYER_REF || coop.peers.values().any(|p| p.actor == Some(h.target));
                if !coop.friendly_fire && (on_player || rt.as_deref().is_some_and(|rt| rt.game.is_coop_companion(h.target))) {
                    info!("co-op: player {}'s hit on {} dropped: friendly fire is off", id + 1, h.target);
                    continue;
                }
                // The host's world: the target loaded and in reach, the damage the
                // weapon's (`checks::hit`). The host's own player is checked by its feet.
                let verdict = match (sim.as_deref(), guest_at(coop, id)) {
                    (Some(sim), Some(g)) => {
                        let w = checks::SimWorld { sim, combat: combat.as_deref(), phys: phys.as_deref() };
                        checks::hit(&w, &g, &hit_view(&h))
                    }
                    _ => Err(nvf_coop::world::why::NO_STATE),
                };
                if let Err(why) = verdict {
                    refused_hit(coop, id, &hit_view(&h), why, now);
                    continue;
                }
                if let Some(sim) = sim.as_deref() {
                    let w = checks::SimWorld { sim, combat: combat.as_deref(), phys: phys.as_deref() };
                    h = clamp_limb(h, checks::limb_cap(&w, hit.weapon, hit.dealt));
                    // Where it struck counts only near the target as this world has it.
                    h.more.hit_pos = checks::hit_point(&w, &hit_view(&h));
                }
                info!("co-op: player {} ({by}) hit {} for {:.1}", id + 1, h.target, h.dealt);
                remote_hits.write(RemoteHit { by, hit: h, from_guest: true });
            }
            // One of the host's actors hit this player there.
            Event::Hit { by, hit, .. } => {
                let h = relayed_hit(&hit);
                info!("co-op: {} hit this player for {:.1} in the host's world", if by == 0 { "something".to_string() } else { FormId(by).to_string() }, h.dealt);
                remote_hits.write(RemoteHit { from_guest: false, by: FormId(by), hit: RelayedHit { target: FormId::PLAYER_REF, ..h } });
            }
            // A guest's revive of another guest, on the host: checked against the
            // target's actor here (down, the reviver at its body), then passed on to it.
            Event::ReviveAsked { by, target, perks } => {
                if !is_host {
                    continue;
                }
                let verdict = match (guest_at(coop, by), coop.peers.get(&target)) {
                    (Some(g), Some(t)) => match t.body.or_else(|| t.newest().map(|s| s.feet)).zip(t.newest().map(|s| space_of(s.place))) {
                        Some((feet, space)) => checks::revive(t.down, &g, (space, feet)),
                        None => Err(nvf_coop::world::why::NO_STATE),
                    },
                    _ => Err(nvf_coop::world::why::NO_STATE),
                };
                if let Err(why) = verdict {
                    refused(coop, by, why, now);
                    // The reviver hears why, and uses nothing (#7747).
                    if let Some(link) = coop.link.as_ref() {
                        link.relay_revive_answer(target, by, revive_answer_of(why));
                    }
                    continue;
                }
                info!("co-op: player {} revives player {}: passed on", by + 1, target + 1);
                if let Some(link) = coop.link.as_mut() {
                    link.relay_revive(target, by, perks);
                }
            }
            Event::Revived { by, perks } => {
                // On the host: checked against its world first (the host's own player
                // down, the reviver at its body). A guest is revived as the host says, or
                // as another guest did once the host passed it on ([`Event::ReviveAsked`]).
                if is_host {
                    let down = rt.as_deref().is_some_and(|rt| rt.game.is_dead(FormId::PLAYER_REF));
                    let body = player.as_deref().zip(loc.as_deref()).map(|(p, l)| (space_of(place_of(l)), p.feet));
                    let verdict = match (guest_at(coop, by), body) {
                        (Some(g), Some(body)) => checks::revive(down, &g, body),
                        _ => Err(nvf_coop::world::why::NO_STATE),
                    };
                    if let Err(why) = verdict {
                        refused(coop, by, why, now);
                        if let Some(link) = coop.link.as_ref() {
                            link.send_revive_answer(by, revive_answer_of(why));
                        }
                        continue;
                    }
                }
                // The reviver uses its item, and says so, only once this answers that the
                // revive took (#7747).
                let taken = rt.as_deref().is_some_and(|rt| rt.game.is_dead(FormId::PLAYER_REF));
                if let Some(link) = coop.link.as_ref() {
                    let answer = if taken { net::revive_answer::UP } else { net::revive_answer::NOT_DOWN };
                    info!("co-op: revived by player {}: {}", by + 1, if taken { "getting up" } else { "not down here: refused" });
                    link.send_revive_answer(by, answer);
                }
                if let Some(rt) = rt.as_deref_mut().filter(|rt| rt.game.is_dead(FormId::PLAYER_REF)) {
                    rt.game.resurrect(FormId::PLAYER_REF, false);
                    // The reviver's co-op perks are the progress side's (piece 3): none
                    // here yet.
                    let _ = perks;
                    // Up from where the body lies (`player_knockdown.rs`).
                    if let Some(k) = knock.as_deref_mut() {
                        k.revived = true;
                    }
                    coop.downed_at = None;
                    let name = label(by, &coop.peers.get(&by).map_or(String::new(), |p| p.name.clone()));
                    coop.revived_by = Some(name.clone());
                    notes.push(trf("{name} revived you", &[("name", &name)]));
                }
            }
            // A downed player's answer to a revive: this player's own (spend the item, or
            // say why not; `revive::Reviving`), or, on the host, one for another guest,
            // passed on to it.
            Event::ReviveAnswered { target, by, answer } => {
                let me = coop.link.as_ref().and_then(|l| l.id());
                if is_host && by != 0 {
                    if let Some(link) = coop.link.as_ref() {
                        link.relay_revive_answer(target, by, answer);
                    }
                } else if me == Some(by) {
                    match sim.as_deref_mut() {
                        Some(sim) => {
                            if let Some(n) = coop.reviving.answered(&mut sim.world, target, answer) {
                                notes.push(n);
                            }
                        }
                        None => info!("co-op: player {}'s answer to this player's revive came with no world to use the item from", target + 1),
                    }
                }
            }
            Event::Lines(lines) => coop.host_lines = Some((now, lines)),
            Event::Presence { list: net::LIST_ENABLED, serial, page, pages, refs } => coop.presence.hear(serial, page, pages, refs),
            Event::Presence { list: net::LIST_OPEN, serial, page, pages, refs } => coop.doors_heard.hear(serial, page, pages, refs),
            Event::Presence { .. } => {}
            Event::Wear(npcs) => coop.wear_heard.extend(npcs),
            Event::Door { id, reference, open } => {
                // A guest's door: the host's world has it loaded, unlocked and at hand.
                if is_host {
                    let verdict = match (sim.as_deref(), guest_at(coop, id)) {
                        (Some(sim), Some(g)) => checks::door(&checks::SimWorld { sim, combat: combat.as_deref(), phys: phys.as_deref() }, &g, reference),
                        _ => Err(nvf_coop::world::why::NO_STATE),
                    };
                    if let Err(why) = verdict {
                        refused(coop, id, why, now);
                        continue;
                    }
                    // Checked: the other guests get it too.
                    if let Some(link) = coop.link.as_mut() {
                        link.relay_door(id, reference, open);
                    }
                }
                coop.doors_in.push((id, reference, open));
            }
            // A voice frame (`voice`): a guest's goes on to the others once the guard took it.
            Event::Voice(f) => {
                if is_host {
                    voice::relay(coop, &f);
                }
                coop.voice_heard.push(f);
            }
            // An optional item-use event (`puppet_use`): a guest's goes on to the other
            // guests that negotiated the lane once the guard took it and the guest is live.
            Event::ItemUse(u) => {
                if is_host {
                    let ok = coop.peers.get(&u.player).is_some_and(|p| {
                        !p.lost && p.samples.back().is_some_and(|&(_, s)| !s.has(flag::DOWN))
                    });
                    if ok {
                        if let Some(link) = coop.link.as_ref().filter(|l| l.is_host()) {
                            link.relay_item_use(u.player, u);
                        }
                    }
                }
                coop.uses_heard.push(u);
            }
            // What the host's NPCs or another player did ([`acts`]).
            Event::Acts { from, acts } => {
                let mut npcs_acts = Vec::new();
                for a in &acts {
                    match (a.who, a.what) {
                        (nvf_coop::acts::Who::Npc(r), nvf_coop::acts::What::Moves { swimming, in_air }) => {
                            if traced(r) {
                                info!("co-op trace: {r:08X} is told swimming {swimming}, in the air {in_air}");
                            }
                            coop.npc_moves.entry(r).or_default().told(now, swimming, in_air);
                        }
                        (who, nvf_coop::acts::What::Reacts { location }) => coop.reactions.push((who, location, now)),
                        (nvf_coop::acts::Who::Npc(r), nvf_coop::acts::What::Limps { on }) => {
                            coop.npc_limps.insert(r, (on, now));
                        }
                        (nvf_coop::acts::Who::Player(id), nvf_coop::acts::What::Limps { on }) => {
                            if let Some(p) = coop.peers.get_mut(&id) {
                                p.limps = Some((on, now));
                            }
                        }
                        // In their place among its poses ([`replication`]).
                        (nvf_coop::acts::Who::Npc(_), _) => npcs_acts.push(*a),
                        (nvf_coop::acts::Who::Player(id), nvf_coop::acts::What::Attack(k)) => {
                            if let Some(p) = coop.peers.get_mut(&id) {
                                p.told = Some((a.count, k));
                            }
                        }
                        (nvf_coop::acts::Who::Player(_), _) => {}
                    }
                }
                if !npcs_acts.is_empty() && !is_host {
                    coop.repl.inbox.push(Event::Acts { from, acts: npcs_acts });
                }
            }
            Event::Scene(v) => coop.scene.heard = Some((v, now)),
            Event::Clock(c) => {
                // Not before this game is kept as the guest's own.
                if let Some(sim) = sim.as_deref_mut().filter(|_| solo.is_some()) {
                    let ahead = take_clock(&mut sim.world, c);
                    let steady = coop.clock_heard.replace(now).is_some_and(|t| now - t <= CLOCK_STEADY);
                    if let (Some(h), Some(rt)) = (guest_hours_passed(ahead, steady), rt.as_deref_mut()) {
                        let p = nvf_play::script::with_world(rt, sim, |rt| rt.game.pass_hours(h, false));
                        let needs: Vec<String> = p.needs.iter().map(|&(c, a, b)| format!("{c}: {a:.0} -> {b:.0}")).collect();
                        info!("co-op: the host's clock went {h:.2} h ahead (a wait or a sleep): they pass for this player too; needs {}", needs.join(", "));
                    }
                }
            }
            Event::Unlocked { id, reference, terminal } => {
                // A guest's unlock: the host's world has the lock there and the guest at it.
                if is_host {
                    let verdict = match (sim.as_deref(), guest_at(coop, id)) {
                        (Some(sim), Some(g)) => checks::unlock(&checks::SimWorld { sim, combat: combat.as_deref(), phys: phys.as_deref() }, &g, reference, terminal),
                        _ => Err(nvf_coop::world::why::NO_STATE),
                    };
                    if let Err(why) = verdict {
                        refused(coop, id, why, now);
                        continue;
                    }
                    // Checked: the other guests get it too.
                    if let Some(link) = coop.link.as_mut() {
                        link.relay_unlock(id, reference, terminal);
                    }
                }
                if let (Some(rt), Some(sim)) = (rt.as_deref_mut(), sim.as_deref_mut()) {
                    if unlock(sim, &mut rt.game, FormId(reference), terminal) {
                        info!("co-op: {} unlocked {reference:#010X}{}", label(id, &coop.peers.get(&id).map_or(String::new(), |p| p.name.clone())), if terminal { " (a terminal)" } else { "" });
                    }
                }
            }
            // For `replication::replicate`.
            // The players' actions (`social`).
            Event::Reliable { id, item } if item.first() == Some(&nvf_coop::action::ACTION) => coop.actions_in.push((id, item)),
            // Shared progress (`progress`).
            Event::Reliable { id, item } if nvf_coop::progress::is_progress_item(&item) => coop.progress.heard.push((id, item)),
            // Code Mods 0.3 Pillar 1 (`coop-net`).
            Event::Reliable { id, item } if nvf_coop::codemod_net::is_codemod_item(&item) => coop.codemod.inbound_rel.push((id, item)),
            Event::CodemodUnreliable { id, payload } => coop.codemod.inbound_unrel.push((id, payload)),
            // For `replication::replicate`; a stream started again also sends the host's
            // progress views again from the start.
            e @ (Event::Reliable { .. } | Event::RelReset { .. } | Event::Actors { .. }) => {
                if let Event::RelReset { id } = &e {
                    coop.progress.views.again();
                    coop.codemod.rel_resets.push(*id);
                    // A guest's game started again in its slot: its place waits (places.rs).
                    if is_host {
                        coop.progress.places.started_again(*id);
                    }
                }
                coop.repl.inbox.push(e)
            }
        }
    }
    note_bad(coop);
    for n in notes {
        info!("co-op: {n}");
        if let Some(c) = corner.as_mut() {
            c.push(n.into());
        }
    }
    if let Some(err) = refusal {
        coop.stop_joining();
        coop.fail_detailed(err);
    }
}

/// Guests: go to the host when it is in another space, or too far away outdoors.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn leash(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    (mut player, mut phys): (Option<ResMut<Player>>, Option<ResMut<nvf_play::phys::PhysState>>),
    loc: Option<Res<Location>>,
    loading: Option<Res<Loading>>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    mut travel: MessageWriter<TravelRequest>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
) {
    // A downed guest stays down where it fell (it respawns by the host, `downed`). Not
    // moved before its own game is kept (module notes).
    if !coop.is_guest() || coop.host_lost || at_main_menu(main_menu.as_deref()) || coop.downed_at.is_some() || solo.is_none() {
        return;
    }
    if loading.is_some_and(|l| l.active()) {
        return;
    }
    let now = time.elapsed_secs();
    // The replication build: each player goes where they like (their own doors and fast
    // travel move only them, and the host simulates each one's surroundings); only a
    // script that moves the host's player (a DLC's start, MoveTo) takes the guests along
    // (`replication`'s Summon).
    let Some((interior, w, feet, yaw)) = coop.repl.summon.take() else { return };
    // Beside the host, not on it: a guest put on the host's feet pushed the host 40 units
    // aside, out of a 250-unit greeting's reach, and the greeting never came
    // [observed: buckallobill, in game, FNV 1.4.0.525].
    // Each guest its own place (every guest landed on one spot at Zion).
    let slot = coop.link.as_ref().and_then(|l| l.id()).unwrap_or(1);
    let feet = scene::beside_slot(feet, yaw, slot);
    coop.last_leash = Some(now);
    // Already in the host's place: put there at once, with no loading screen (the Dead Money summon within the bunker showed a loading screen for a step).
    let there = if interior != 0 { Place::Interior(interior) } else { Place::Exterior(w) };
    if loc.as_deref().map(place_of) == Some(there) {
        if let (Some(player), Some(phys)) = (player.as_deref_mut(), phys.as_deref_mut().filter(|p| p.player.is_some() && p.ready_at(feet))) {
            phys.place_player(feet, 60.0, 200.0);
            let at = phys.player.as_ref().map_or(feet, |c| c.feet);
            player.feet = at;
            player.placed = Some(at);
            player.heading = yaw;
            info!("co-op: summoned: to the host at {there:?} {at:?} (guest place {slot}): put there, same place");
            return;
        }
    }
    let (world, interior) = if interior != 0 { (None, Some(interior)) } else { (Some(w), None) };
    info!("co-op: summoned: to the host at {:?} {:?} {feet:?} (guest place {slot})", world, interior);
    travel.write(TravelRequest(Travel { world, interior, feet, heading_deg: yaw.to_degrees(), pitch_deg: None }));
}

/// Draw each other player where the link last put it, in this game's space only.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    loc: Option<Res<Location>>,
    actor_world: Option<Res<ActorWorld>>,
    mut ahead: ResMut<crate::readahead::ReadAhead>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    root: Query<Entity, With<WorldRoot>>,
    roots: Query<(Entity, &RefVisual, &ChildOf)>,
    mut actors: Query<(&mut Transform, Option<&mut Locomotion>), Without<crate::furniture::OnFurniture>>,
    mut holds: Query<&mut WeaponHold>,
    dressed: Query<(Option<&PuppetEquipment>, Has<Puppet>)>,
    (mut fighters, mut attacks, main_menu, mut shots, mut fired, combat): (ResMut<Fighters>, MessageWriter<PlayAttack>, Option<Res<nvf_play::main_menu::MainMenu>>, MessageWriter<PuppetShot>, MessageWriter<nvf_play::combat::ShotFired>, Option<Res<nvf_play::combat::Combat>>),
    (sfx, listener, mut sounds, lying, seats, arm, second): (Option<Res<Sfx>>, Option<Res<Player>>, MessageWriter<PlaySound>, Query<(), Or<(With<Dying>, With<crate::ragdoll::Corpse>)>>, Query<(Has<crate::furniture::SitOn>, Has<crate::furniture::OnFurniture>, Has<crate::furniture::GetUp>)>, Option<Res<nvf_play::armwrestle_coop::ArmBodies>>, Option<Res<SecondListener>>),
) {
    let (Ok(world_root), Some(loc)) = (root.single(), loc) else { return };
    if at_main_menu(main_menu.as_deref()) {
        return;
    }
    let now = time.elapsed_secs();
    // Bodies to take away: of players who left, of players drawn anew, and (once a
    // second) any body of a player that is not its puppet: a stray left behind.
    let sweep = now - coop.swept_at >= SWEEP_EVERY;
    if sweep {
        coop.swept_at = now;
    }
    let mut keep: HashMap<u32, Option<Entity>> = coop.strays.drain(..).map(|r| (r, None)).collect();
    // Players gone (left, or the lobby closed): their aims go with their bodies.
    for &r in keep.keys() {
        fighters.set_puppet(r, None);
    }
    for (&id, p) in coop.peers.iter_mut() {
        if std::mem::take(&mut p.purge) {
            keep.extend(p.references(id).map(|r| (r, None)));
        } else if sweep && p.root.is_some() {
            keep.extend(p.references(id).map(|r| (r, p.root)));
        }
    }
    // Bodies despawned this frame are still in the queries until its end: never taken
    // for a puppet's body again (a body found for one frame, then lost, is drawn anew:
    // a puppet spawned again every frame, never dressed or animated).
    let mut gone = despawn_bodies(&mut commands, &roots, world_root, &keep);
    let here = place_of(&loc);
    let dt = time.delta_secs().min(0.1);
    let mut stats = crate::actors::ActorStats::default();
    for (&id, p) in coop.peers.iter_mut() {
        if p.failed {
            continue;
        }
        let Some((place, feet, yaw, moving)) = p.pose(now - DELAY) else { continue };
        let motion = p.motion(now - DELAY);
        let Some(&(_, newest)) = p.samples.back() else { continue };
        // Up again after being down: its body was a ragdoll. And whatever the reason, a
        // player who is up is never drawn lying (a body that missed getting up).
        let lies = p.root.is_some_and(|e| lying.contains(e));
        // Getting up after a revive ([`revive`]): its body plays the clip where it lay.
        if p.rising.is_some() && p.root.is_some() && !p.redraw {
            continue;
        }
        if std::mem::take(&mut p.redraw) || (lies && !newest.has(flag::DOWN) && !newest.has(flag::LYING) && now >= p.getup_until) {
            if lies {
                info!("co-op: {} is up: drawn standing", label(id, &p.name));
            }
            p.undraw();
        }
        // The world's entities go with the space they belong to: after a trip (here or
        // there), or once its entity is gone, the puppet is spawned again.
        if p.root.is_some_and(|e| roots.get(e).is_err()) {
            p.root = None;
            p.undraw();
        } else if p.drawn_in.is_some_and(|d| d != here || d != place) {
            p.undraw();
        }
        // A player behind a loading screen (a fast travel) is not in the place it was last seen.
        let visible = place == here && !newest.loading();
        // Not here: no body of it here either (one spawned but not yet found as its root
        // would stay frozen where it was).
        if !visible && (p.spawned || p.root.is_some()) {
            p.undraw();
        }
        // Taken away now, before it is spawned again below.
        if std::mem::take(&mut p.purge) {
            gone.extend(despawn_bodies(&mut commands, &roots, world_root, &p.references(id).map(|r| (r, None)).collect()));
        }
        if p.root.is_some_and(|e| gone.contains(&e)) {
            p.root = None;
        }
        let reference = p.reference(id);
        let base = PLAYER_BASE;
        let who = Who { reference, base, creature: false, scale: 1.0, strafe: true, air: newest.has(flag::AIR), jumped: false, at_once: false };
        let sim_world = sim.as_deref().map(|s| &s.world);
        if moving != p.was_moving {
            p.was_moving = moving;
            info!("co-op: {}'s stand-in {} at ({:.0}, {:.0}, {:.0})", label(id, &p.name), if moving { "moves" } else { "stands" }, feet[0], feet[1], feet[2]);
        }
        if let Err(e) = show_actor(&mut commands, world_root, visible, actor_world.as_deref(), sim_world, &mut ahead, &mut stats, &mut parts, &mut models, &roots, &mut actors, who, (&mut p.spawned, &mut p.root), (feet, yaw), moving, dt) {
            warn!("co-op: {} cannot be drawn as {base:#010X}: {e}", label(id, &p.name));
            p.failed = true;
        }
        if p.root.is_some_and(|e| gone.contains(&e)) {
            p.root = None;
        }
        // Its legs take the speed and way it was seen moving over the last moments
        // ([`Peer::motion`]), not the one frame's drawn step `show_actor` gave them (#5532).
        if let Some((t, Some(mut lo))) = p.root.filter(|_| visible).and_then(|e| actors.get_mut(e).ok()) {
            lo.velocity = motion.map_or([0.0; 2], |v| crate::nav::body_velocity(Vec2::from_array(v), yaw, t.scale.x.max(1e-3)));
        }
        if visible && p.spawned {
            p.drawn_in = Some(here);
        }
        let Some(e) = p.root.filter(|_| visible) else {
            p.reset_reload();
            fighters.set_puppet(reference, None);
            continue;
        };
        // The furniture holding the player: its puppet gets on, sits or lies there, and
        // gets off, as an NPC does (`crate::furniture`) [observed: buckallobill, in game,
        // FNV 1.4.0.525: without it players stood on beds, chairs and couches]. Meanwhile
        // the furniture, not the network, places the body (`actors` leaves it out). A body
        // lying down or dead is told to sit nowhere: `furniture::drive_actors` would take
        // the order away again every frame (#7043).
        if let Ok((sitting, on, leaving)) = seats.get(e) {
            // At the arm wrestling table: this game's chair of its side, its own chair
            // numbered apart (`nvf_play::armwrestle_coop::ArmBodies`).
            match arm.as_deref().map_or(newest.furniture, |a| a.player_furniture(id, newest.furniture)) {
                0 if on && !leaving => {
                    commands.entity(e).insert(crate::furniture::GetUp);
                    info!("co-op: {} gets off its furniture", label(id, &p.name));
                }
                f if f != 0 && !sitting && !on && !lying.contains(e) => {
                    commands.entity(e).insert(crate::furniture::SitOn { furniture: f, stay: None, at_once: false });
                    info!("co-op: {} uses furniture {f:#010X}", label(id, &p.name));
                }
                _ => {}
            }
        }
        if let Some(weapon) = act(&mut commands, e, reference, p, newest, now, actor_world.as_deref(), &mut actors, &mut holds, &dressed, &mut fighters, &mut attacks) {
            shots.write(PuppetShot { shooter: FormId(reference), weapon });
            // Its muzzle flash and light, drawn from the weapon's own projectile as an
            // NPC's shot is (`shot_fx`): only the look, the shot itself is its game's.
            if let Some(projectile) = combat.as_deref().and_then(|c| c.forms.chain(weapon, None)?.projectile) {
                let (eye, dir) = shot_ray(feet, newest.yaw, newest.pitch);
                fired.write(nvf_play::combat::ShotFired { projectile, weapon, shooter: FormId(reference), at: Some(eye), dir: Some(dir), mods: 0 });
            }
            if let Some(s) = shot_sound(sfx.as_deref(), listener.as_deref(), second.as_deref(), weapon, feet) {
                debug!("co-op: {} fires {weapon}: sound {}", label(id, &p.name), s.sound);
                sounds.write(s);
            }
        }
    }
}


/// Split screen's player 1 (the host; nvforever `split.rs` sets `NVF_SPLIT_P1=1` and
/// inserts `SecondListener`): player 2, the guest, hears from its stand-in's place in
/// this world, as [`stand_ins`] puts it (the peer's feet, `DELAY` behind), while it is in
/// the host's place, in touch and not at the main menu; its game plays only interface
/// sounds, so this game plays the world's for it (`nvf_play::sfx::SecondListener`).
/// Without the resource, or without `NVF_SPLIT_P1=1` (solo, online co-op): nothing.
fn second_listener(time: Res<Time>, coop: Res<Coop>, loc: Option<Res<Location>>, main_menu: Option<Res<nvf_play::main_menu::MainMenu>>, second: Option<ResMut<SecondListener>>) {
    let Some(mut second) = second else { return };
    let ear = if split_p1() && !at_main_menu(main_menu.as_deref()) { split_ear(&coop, loc.as_deref(), time.elapsed_secs()) } else { None };
    second.set_if_neq(SecondListener(ear));
}

/// Whether this game is split screen's player 1 (`NVF_SPLIT_P1=1`, set by `split.rs`).
fn split_p1() -> bool {
    crate::split::is_p1()
}

/// Where player 2 hears from ([`second_listener`]): its player in this place (named as
/// `split.rs` names it), else the first other player in this place.
fn split_ear(coop: &Coop, loc: Option<&Location>, now: f32) -> Option<Ear> {
    coop.link.as_ref()?;
    let here = place_of(loc?);
    let here_now = |p: &Peer| p.pose(now - DELAY).filter(|(place, ..)| *place == here);
    let live = || coop.peers.values().filter(|p| !p.lost);
    live().filter(|p| p.name == crate::split::P2_NAME).find_map(here_now).or_else(|| live().find_map(here_now)).map(|(_, feet, yaw, _)| ear_at(feet, yaw))
}

/// Where a player standing at `feet` facing `yaw` (the compass heading it sends, its
/// `Player::heading`) hears from: the standing eye height above its feet
/// (`nvf_play::player::EYE_HEIGHT`) [design: a crouching or downed player 2 is heard
/// for as standing].
fn ear_at(feet: [f32; 3], yaw: f32) -> Ear {
    Ear { eye: [feet[0], feet[1], feet[2] + nvf_play::player::EYE_HEIGHT], heading: yaw }
}

/// The host: each other player as an actor of this world (module notes), made when it
/// is first seen, put where it is each frame, and enabled only while it is here and in
/// touch, down too ([`stand_in_presence`]); the actors of players who left, or of a game no longer hosted, are
/// deleted. The hits this world's actors land on them go to their games.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn stand_ins(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    loc: Option<Res<Location>>,
    actor_world: Option<Res<ActorWorld>>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut hit_poses: Option<ResMut<nvf_play::hitvol::CoopHitPoses>>,
    (mut stats, main_menu, mut peer_actors, mut meltdown): (ResMut<CombatStats>, Option<Res<nvf_play::main_menu::MainMenu>>, Option<ResMut<nvf_play::coop_downed::CoopPeerActors>>, Option<ResMut<nvf_play::coop_downed::CoopMeltdown>>),
    mut combat: Option<ResMut<nvf_play::combat::Combat>>,
    mut seat: Option<ResMut<nvf_play::coop_downed::CoopSeat>>,
) {
    let coop = &mut *coop;
    let host = coop.link.as_ref().is_some_and(|l| l.is_host());
    // This game's seat, for what only the host's world makes (`nvf_play::combat`'s death drops).
    if let Some(seat) = seat.as_deref_mut() {
        let want = nvf_play::coop_downed::CoopSeat { host, guest: coop.link.as_ref().is_some_and(|l| !l.is_host()) };
        if *seat != want {
            *seat = want;
        }
    }
    let (Some(sim), Some(rt)) = (sim.as_deref_mut(), script.as_deref_mut().and_then(|s| s.rt.as_mut())) else { return };
    // Shared faction standing counts in a hosted world only (`fnv_game::coop_standing`).
    let shared = host && coop.shared_standing;
    if rt.game.coop_standing.on != shared {
        info!("co-op: shared faction standing {}", if shared { "on: each player's own disguises count" } else { "off" });
        rt.game.coop_standing.on = shared;
    }
    if !host && !rt.game.coop_standing.worn.is_empty() {
        rt.game.coop_standing.worn.clear();
    }
    // Made again below, for the stand-ins that are in this world this frame.
    if let Some(h) = hit_poses.as_deref_mut().filter(|h| !h.0.is_empty()) {
        h.0.clear();
    }
    let kept: HashSet<FormId> = if host { coop.peers.values().filter_map(|p| p.actor).collect() } else { HashSet::new() };
    for r in rt.game.coop_actors.keys().copied().collect::<Vec<_>>() {
        if !kept.contains(&r) {
            let _ = sim.world.set_deleted(r, true);
            rt.game.coop_actors.remove(&r);
            rt.game.coop_standing.worn.remove(&r);
            rt.game.coop_weapons.remove(&r);
            rt.game.coop_player_perks.remove(&r);
            rt.game.coop_player_vars.retain(|(_, p), _| *p != r);
            rt.game.coop_trigger_spent.retain(|(_, p)| *p != r);
            rt.game.extra.remove(&r);
            info!("co-op: {r}, a player's actor, is gone");
        }
    }
    // The guests' stand-ins, for the progress side (`nvf_play::coop_downed`).
    if let Some(pa) = peer_actors.as_deref_mut() {
        let want: BTreeMap<u8, FormId> = if host { coop.peers.iter().filter_map(|(&id, p)| Some((id, p.actor?))).collect() } else { BTreeMap::new() };
        if pa.0 != want {
            pa.0 = want;
        }
    }
    // The guests with Meltdown, by their stand-ins (`nvf_play::combat`'s Meltdown asks).
    if let Some(m) = meltdown.as_deref_mut() {
        let want: std::collections::BTreeSet<FormId> = if host { coop.peers.values().filter_map(|p| Some((p.actor?, p.samples.back()?.1.more))).filter(|(_, more)| more & net::more_flag::MELTDOWN != 0).map(|(a, _)| a).collect() } else { Default::default() };
        if m.0 != want {
            m.0 = want;
        }
    }
    // The guests holding a block, for the host's NPCs' blows (`Combat::coop_guards`), and the
    // players whose blocks stopped a blow since, for the other players' copies of them.
    if let Some(c) = combat.as_deref_mut() {
        let want = if host { guest_guards(actor_world.as_deref(), coop.peers.values().map(|p| (p.actor, p.samples.back().map(|(_, s)| *s)))) } else { HashMap::new() };
        if c.coop_guards.guests != want {
            c.coop_guards.guests = want;
        }
        let blocked = std::mem::take(&mut c.coop_guards.blocked);
        if let Some(link) = coop.link.as_ref().filter(|_| host) {
            for stand_in in blocked {
                if let Some((&id, _)) = coop.peers.iter().find(|(_, p)| p.actor == Some(stand_in)) {
                    link.count_block_hit(id);
                }
            }
        }
    }
    if !host {
        stats.coop_hits.clear();
        return;
    }
    if let Some(link) = coop.link.as_ref() {
        for (by, h) in stats.coop_hits.drain(..) {
            let Some((&id, _)) = coop.peers.iter().find(|(_, p)| p.actor == Some(h.target)) else { continue };
            // Friendly Fire off: a player's hit, or a player's companion's, hurts
            // no other player.
            if !coop.friendly_fire && by.is_some_and(|b| rt.game.is_coop_player(b) || rt.game.is_coop_companion(b)) {
                info!("co-op: a hit on player {} by {} dropped: friendly fire is off", id + 1, by.map_or(String::new(), |b| b.to_string()));
                continue;
            }
            info!("co-op: {} hit player {} for {:.1}", by.map_or("something".to_string(), |b| b.to_string()), id + 1, h.dealt);
            link.send_hit_to(id, by.map_or(0, |b| b.0), hit_view(&h));
        }
    }
    let Some(loc) = loc.filter(|_| !at_main_menu(main_menu.as_deref())) else { return };
    if let Some(link) = coop.link.as_ref() {
        if let Ok(c) = sim.world.calendar() {
            link.set_clock(net::ClockView { year: c.year, month: c.month, day: c.day, hour: c.hour, days_passed: c.days_passed });
        }
        let players: HashMap<FormId, u8> = coop.peers.iter().filter_map(|(&id, p)| Some((p.actor?, id))).collect();
        let said: Vec<fnv_game::game::Speech> = rt.game.speech.iter().cloned().chain(conversation_line(&rt.game)).collect();
        link.set_lines(lines_out(&said, |r| players.get(&r).copied()));
        // The host's world's presence, made again when it changed (or now and then: a
        // load makes a new world).
        let now = time.elapsed_secs();
        let serial = sim.world.presence_serial();
        if coop.presence_made.is_none_or(|(s, at)| s != serial || now - at >= PRESENCE_REMAKE) {
            coop.presence_made = Some((serial, now));
            // The replication build's change log carries the enabled flags (`replication`).
            let _ = (serial, presence_of);
        }
    }
    let here = place_of(&loc);
    let now = time.elapsed_secs();
    let cell = sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell);
    for (&id, p) in coop.peers.iter_mut() {
        let (Some((place, feet, yaw, _)), Some(&(_, newest))) = (p.pose(now - DELAY), p.samples.back()) else { continue };
        let r = match p.actor {
            Some(r) => r,
            None => match sim.world.place(FormId(PLAYER_BASE), cell, feet, [0.0, 0.0, yaw], 1) {
                Ok(r) => {
                    rt.game.coop_actors.insert(r, p.world_name().to_owned());
                    info!("co-op: {} is {r} in this world", label(id, &p.name));
                    // Its look and its puppet go under the new reference.
                    if let Some(w) = actor_world.as_deref() {
                        if let Ok(mut looks) = w.looks.lock() {
                            if let Some(l) = looks.remove(&(PUPPET_REF + id as u32)) {
                                looks.insert(r.0, l);
                            }
                        }
                    }
                    p.undraw();
                    p.actor = Some(r);
                    r
                }
                Err(e) => {
                    warn!("co-op: {} cannot be an actor of this world: {e}", label(id, &p.name));
                    continue;
                }
            },
        };
        // In the guest's own cell, where it is (a guest away from the host is in
        // the world there, for the AI the host runs in its surroundings, `areas`).
        let own_cell = match place {
            Place::Interior(c) => Some(FormId(c)),
            // Outdoors: the grid cell under its feet (far away in the host's worldspace too).
            Place::Exterior(w) => sim.world.placed.world_grid.get(&FormId(w)).and_then(|g| g.get(&fnv_world::cell_of(feet[0], feet[1]))).copied().or(if place == here { cell } else { None }),
        };
        // The place it is met and hit at is the guest's own, carried on from its newest
        // state, not the smoothed place its puppet is drawn at (`Peer::hit_feet`).
        let hit_feet = p.hit_feet(now, place).unwrap_or(feet);
        if let Ok(s) = sim.world.get(r) {
            s.pos = hit_feet;
            s.rot = [0.0, 0.0, yaw];
            s.cell = own_cell.or(cell);
        }
        let (live, hittable) = stand_in_presence(place == here || own_cell.is_some(), p.lost, newest.has(flag::DOWN), newest.loading());
        let was = sim.world.is_enabled(r).unwrap_or(true);
        let _ = sim.world.set_enabled(r, live);
        // Enabled again (back in touch, or back in this world): a body of it spawned while it
        // was disabled was hidden for good (`nvf_play::activate::sync_visuals` hides a new
        // `RefVisual` of an absent reference, and no `RefChanged` comes for a stand-in), so
        // it is drawn anew. Not while it gets up from a revive (`revive`): that body is shown.
        if live != was {
            info!("co-op: {}'s stand-in {} this world", label(id, &p.name), if live { "is back in" } else { "is out of" });
        }
        if live && !was && p.rising.is_none() {
            p.redraw = true;
        }
        if let Some(h) = hit_poses.as_deref_mut().filter(|_| hittable && host) {
            h.0.insert(r.0, nvf_play::hitvol::CoopHitPose { feet: hit_feet, crouched: newest.has(flag::SNEAKING) });
        }
        if let Some(name) = rt.game.coop_actors.get_mut(&r) {
            p.update_stand_in_name(name);
        }
        let x = rt.game.extra.entry(r).or_default();
        x.ai_off = true;
        x.force_sneak = newest.has(flag::SNEAKING);
        // What it wears, for its own disguises (`fnv_game::coop_standing`).
        let worn: Vec<FormId> = newest.worn().iter().map(|&w| FormId(w)).collect();
        if rt.game.coop_standing.worn.get(&r) != Some(&worn) {
            rt.game.coop_standing.worn.insert(r, worn);
        }
        // What it fights with, for the alarms its enemies raise (`Game::strength_now`).
        match newest.weapon {
            0 => rt.game.coop_weapons.remove(&r),
            w => rt.game.coop_weapons.insert(r, FormId(w)),
        };
    }
}

/// Whether a block-hit count (`PlayerState::blocks`, `NpcState::blocks` under `mask`) went up
/// since the last state: one block hit to play. `seen` holds the count played up to; the first
/// state only sets it (the blows before it are not played).
fn block_pulse(seen: &mut Option<u8>, count: u8, mask: u8) -> bool {
    let count = count & mask;
    seen.replace(count).is_some_and(|was| was != count)
}

/// The guests blocking now, by their stand-in actors, each with the way it faces (horizontal,
/// game space, as the host's own player's guard has it): a guest holds a block while its state
/// says so and it is not down.
fn guest_guards(world: Option<&ActorWorld>, peers: impl Iterator<Item = (Option<FormId>, Option<PlayerState>)>) -> HashMap<FormId, [f32; 2]> {
    peers
        .filter_map(|(actor, state)| Some((actor?, state?)))
        // As the host's own player (`Combat::player_blocks`): a block only with a melee weapon or
        // fists in hand, whatever bit the guest sends.
        .filter(|(_, s)| s.more & net::more_flag::BLOCKING != 0 && s.has(flag::DRAWN) && !s.has(flag::DOWN) && is_melee(world, (s.weapon != 0).then_some(FormId(s.weapon))))
        .map(|(actor, s)| (actor, [s.yaw.sin(), s.yaw.cos()]))
        .collect()
}

/// What a host's NPC says of its block to the guests ([`NpcState::blocks`]): whether it holds
/// one, and a count of the blows it took.
fn npc_blocks(fighters: &Fighters, r: u32) -> u8 {
    (fighters.block_hits(r) & npc_block::COUNT) | if fighters.blocking(r) { npc_block::BLOCKING } else { 0 }
}

/// A guest's stand-in on the host: (enabled in this world, hit where it stands). Enabled
/// while it is in this place (or its own cell is in this world), in touch, and not behind
/// a loading screen, down or not:
/// a downed player is dead here (`downed_body`), which keeps fights and searches off it, and
/// its body must stay drawn on every screen until it is revived or respawns (#6095: a
/// disabled stand-in's body was hidden while down and stayed hidden after a revive). Only
/// hits leave a downed one alone.
fn stand_in_presence(in_world: bool, lost: bool, down: bool, loading: bool) -> (bool, bool) {
    let live = in_world && !lost && !loading;
    (live, live && !down)
}

/// A host's NPCs as it draws them, for the guests (module notes).
#[allow(clippy::type_complexity)]
fn share_npcs(
    mut coop: ResMut<Coop>,
    actors: Query<(&RefVisual, &Transform, Option<&Locomotion>, Option<&WeaponHold>, Has<Dying>, &InheritedVisibility, Option<&crate::furniture::OnFurniture>, Option<&crate::outfits::Dressed>, Option<&crate::creature_stance::CreatureStance>), (With<crate::limbs::ActorRig>, Without<Puppet>)>,
    (fighters, mut times): (Res<Fighters>, Option<ResMut<AttackTimes>>),
    mut attacks: MessageReader<PlayAttack>,
    (mut told, mut sent_at): (Local<usize>, Local<HashMap<u32, [f32; 3]>>),
    (mut sim, actor_world, time, combat): (Option<ResMut<nvf_play::sim::SimState>>, Option<Res<ActorWorld>>, Res<Time>, Option<Res<nvf_play::combat::Combat>>),
    (residents, streamer, world, mut script): (Option<Res<Residents>>, Res<Streamer>, Option<Res<WorldData>>, Option<ResMut<nvf_play::script::ScriptState>>),
) {
    let coop = &mut *coop;
    let Some(link) = coop.link.as_ref().filter(|l| l.is_host()) else {
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.party.undrawn.clear();
        }
        attacks.clear();
        coop.npc_begun.clear();
        coop.npc_turns.clear();
        if let Some(t) = times.as_mut().filter(|t| t.begun.is_some()) {
            t.begun = None;
        }
        return;
    };
    let mut turns = std::mem::take(&mut coop.npc_turns);
    if let Some(t) = times.as_mut() {
        turns.append(t.begun.get_or_insert_default());
    }
    for a in std::mem::replace(&mut coop.npc_begun, attacks.read().copied().collect()) {
        let turn = turns.iter().position(|(b, _)| *b == a).map(|i| turns.remove(i).1);
        if let Some(act) = coop.npc_attacks.entry(a.actor).or_default().note(&a, turn) {
            if traced(a.actor) {
                info!("co-op trace: {:08X} began act {}: {:?}", a.actor, act.count, act.what);
            }
            coop.repl.npc_acts.push(act);
        }
    }
    // Those of the attacks asked for this frame, if they have started already.
    turns.retain(|(b, _)| coop.npc_begun.contains(b));
    coop.npc_turns = turns;
    if coop.peers.is_empty() {
        coop.repl.npc_acts.clear();
        coop.repl.host_npcs.clear();
        coop.repl.host_vitals.clear();
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.party.undrawn.clear();
        }
        return;
    }
    // The other players' actors are drawn as puppets here (the puppet only says so once
    // it is first posed, `act`): a guest's own stand-in, sent as an NPC, stood frozen where
    // it was first drawn.
    let players: HashSet<u32> = coop.peers.values().filter_map(|p| p.actor).map(|r| r.0).collect();
    // The residents the host's AI moves, drawn or not, worked out once for all below.
    let began = std::time::Instant::now();
    let mut simulated = match (residents.as_deref(), world.as_deref()) {
        (Some(res), Some(world)) => res.simulated_poses(world, &streamer, |_, _, _| true),
        _ => Vec::new(),
    };
    coop.areas.poses_secs += began.elapsed().as_secs_f64();
    // Those round a guest away from the host and not drawn (`areas`), as
    // `Residents::simulated_undrawn` has them.
    let undrawn: Vec<_> = match world.as_deref() {
        Some(world) if !streamer.coop_areas.is_empty() => simulated.iter().filter(|u| !crate::residents::in_cells(world, &streamer, u.2, u.3)).copied().collect(),
        _ => Vec::new(),
    };
    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
        rt.game.party.undrawn = undrawn.iter().map(|&(r, _, space, feet, ..)| {
            let (fnv_nav::Space::Interior(c) | fnv_nav::Space::World(c)) = space;
            (FormId(r), (FormId(c), feet))
        }).collect();
    }
    // Hostile to the players in this game: fighting one or ready to attack one, as this
    // game's compass judges it for its own player. A guest's game runs none of the
    // host's scripts (StartCombat, SetEnemy, a faction's turn) and has no fights of its
    // own, so its compass shows what the host's world says (a faction turned on the
    // host showed 0 hostile on the guest's compass otherwise) [observed: buckallobill, in game, FNV 1.4.0.525].
    let mut hostile: HashSet<u32> = HashSet::new();
    // The weapon a weapon use (a Use Weapon package, the UseWeapon function) has it fire:
    // the combat AI's pose has none for it, so a guest drew its shots as punches with no
    // gun in its hands [observed: buckallobill, in game, FNV 1.4.0.525].
    let mut using: HashMap<u32, FormId> = HashMap::new();
    // The hurt ones (reference, Health now, its full value, whom it fights): the guests'
    // enemy health bars read it (`Value::Health`).
    // Read a few times a second, not every frame; between, the last reading stands.
    let mut hurt: Vec<(u32, f32, f32, Option<u32>)> = Vec::new();
    let read_health = time.elapsed_secs() - coop.repl.vitals_at >= HEALTH_EVERY;
    // Hurt at the last reading: a one that dies since still goes with Health 0.
    let was_hurt: HashSet<u32> = coop.repl.host_vitals.keys().copied().collect();
    // Sent below where they are not drawn: the players' own bodies are not.
    simulated.retain(|u| u.0 != FormId::PLAYER_REF.0 && !is_puppet(u.0) && !players.contains(&u.0));
    if let (Some(rt), Some(sim)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim.as_deref_mut()) {
        let refs: Vec<u32> = actors.iter().map(|(v, ..)| v.0).filter(|r| !is_puppet(*r) && !players.contains(r)).chain(simulated.iter().map(|u| u.0)).collect();
        let others: Vec<FormId> = players.iter().map(|&p| FormId(p)).collect();
        nvf_play::script::with_world(rt, sim, |rt| {
            let g = &mut rt.game;
            for r in refs {
                let id = FormId(r);
                if g.is_dead(id) {
                    // A killed actor keeps Health 0 on the guests, not its full value.
                    if read_health {
                        let full = g.max_health(id);
                        let cur = fnv_game::functions::actor_health(g, id).unwrap_or(full);
                        if let Some(now) = replication::vitals_reading(true, was_hurt.contains(&r), cur as f32, full as f32) {
                            hurt.push((r, now, full as f32, None));
                        }
                    }
                    continue;
                }
                let fighting = g.awareness.get(id).and_then(|a| a.combat_target()).is_some_and(|(t, _)| t == FormId::PLAYER_REF || others.contains(&t));
                if fighting || g.would_attack(id, FormId::PLAYER_REF) {
                    hostile.insert(r);
                }
                if let Some(w) = g.active_weapon_use(id).and_then(|u| u.weapon) {
                    using.insert(r, w);
                }
                if read_health {
                    let full = g.max_health(id);
                    let cur = fnv_game::functions::actor_health(g, id).unwrap_or(full);
                    if let Some(now) = replication::vitals_reading(false, false, cur as f32, full as f32) {
                        hurt.push((r, now, full as f32, g.awareness.get(id).and_then(|a| a.combat_target()).map(|(t, _)| t.0)));
                    }
                }
            }
        });
    }
    // The DT and DR each wears (Living Anatomy's line on a guest).
    if read_health {
        coop.repl.vitals_at = time.elapsed_secs();
    }
    let vitals: HashMap<u32, replication::Vitals> = hurt
        .into_iter()
        .map(|(r, cur, full, target)| {
            let (dt, dr) = match (combat.as_deref(), sim.as_deref_mut()) {
                (Some(c), Some(sim)) => nvf_play::combat::target_armor(c, script.as_deref_mut(), sim, FormId(r)),
                _ => (0.0, 0.0),
            };
            (r, replication::Vitals { cur, full, dt, dr, target })
        })
        .collect();
    if read_health {
        coop.repl.host_vitals = vitals;
    }
    // What decides each one's look: its base, and the level and rolls its leveled picks
    // were drawn with ([`follow_looks`]).
    let rolls = actor_world.as_deref().and_then(|w| w.rolls.lock().ok().map(|r| r.clone())).unwrap_or_default();
    let mut npcs = Vec::new();
    let mut moving = HashSet::new();
    let being_put_on = residents.as_deref().map(|res| res.being_put_on()).unwrap_or_default();
    // Knocked down and lying here: the guests' copies lie too.
    let knocked = |r: u32| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.knockout(FormId(r)).is_some_and(|k| k.lying()));
    // A knocked-down body lies and gets up as a `Dying` too (`knockouts.rs`): only the
    // dead are sent as dead, or a guest's copy died with it and was raised again when it
    // stood up, without its get-up.
    let out_cold = |r: u32| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.knockout(FormId(r)).is_some() && !rt.game.is_dead(FormId(r)));
    for (v, t, lo, hold, dying, seen, on, dressed, stance) in &actors {
        // The dead too, out of sight or not: a guest lays its own body down.
        if (!seen.get() && !dying) || is_puppet(v.0) || players.contains(&v.0) || !feet_placed(t.translation.to_array()) {
            continue;
        }
        let r = v.0;
        let pitch = fighters.pitch(r);
        let mut flags = 0;
        flags |= if lo.is_some_and(|l| l.velocity[0].hypot(l.velocity[1]) > 1.0) { npc_flag::MOVING } else { 0 };
        // A creature holds no weapon: its stance drawn is its weapon out (the guest
        // plays its attacks only while it is drawn; a deathclaw clawed a guest for 125
        // a blow while standing still on the guest's screen) [observed: owner, co-op
        // pilot 2026-12-01].
        flags |= if hold.is_some_and(|h| h.drawn) || stance.is_some_and(|s| s.drawn) { npc_flag::DRAWN } else { 0 };
        flags |= if lo.is_some_and(|l| l.sneaking) { npc_flag::SNEAKING } else { 0 };
        // Swimming or in the air, as its clips here have it (`swimming.rs`, `actor_jumps.rs`);
        // a dead or knocked-down body plays neither.
        let (swims, flies) = lo.filter(|_| !dying).map_or((false, false), |l| (l.swimming, l.in_air));
        let limps = lo.is_some_and(|l| l.limping);
        if swims || flies || limps || coop.npc_attacks.contains_key(&r) {
            let acts = coop.npc_attacks.entry(r).or_default();
            acts.moves(swims, flies);
            acts.limps(limps);
            moving.insert(r);
        }
        flags |= if dying && !out_cold(r) { npc_flag::DEAD } else { 0 };
        flags |= if knocked(r) { npc_flag::KNOCKED } else { 0 };
        flags |= if pitch.is_some() { npc_flag::AIMING } else { 0 };
        flags |= if fighters.sights(r) { npc_flag::SIGHTS } else { 0 };
        // Getting off, or asked to while still getting on, is sent as off: a guest starts
        // its own getting-off clip with the host's, not once the host's has ended (then it
        // stood up 3.4 s late and was put 187 units on where the host had walked it
        // meanwhile) [observed: buckallobill, in game, FNV 1.4.0.525].
        // Drawn but not seated yet while it is put on at once: sent as on.
        let (furniture, seated) = sent_furniture(on.map(|f| (f.furniture(), f.seated(), f.leaving())), being_put_on.get(&r).copied());
        flags |= if seated { npc_flag::SEATED } else { 0 };
        // Drawn here further on than last frame than any run goes (a guest
        // put the Dead Horses 153-160 units on with no pause in these states).
        if let Some(was) = sent_at.insert(r, t.translation.to_array()) {
            let far = (t.translation.x - was[0]).hypot(t.translation.y - was[1]);
            if far > NPC_JUMP {
                info!("co-op: {r:08X} drawn here {far:.0} units on from last frame (sent so){}", if furniture != 0 { ", on furniture" } else { "" });
            }
        }
        let level = actor_world.as_deref().map_or(fnv_sim::zones::LevelAt::plain(0), |w| w.level(r));
        npcs.push(NpcState {
            reference: r,
            feet: t.translation.to_array(),
            heading: crate::nav::tr_heading(t),
            pitch: pitch.unwrap_or(0.0),
            flags,
            // Its fighting pose's weapon, else its weapon use's, else the one drawn on it.
            weapon: fighters.weapon(r).or_else(|| using.get(&r).copied()).or_else(|| dressed.and_then(|d| d.weapon).filter(|_| hold.is_some_and(|h| h.drawn))).map_or(0, |w| w.0),
            attacks: coop.npc_attacks.get(&r).map_or(0, |n| n.attacks as u8),
            blocks: npc_blocks(&fighters, r),
            furniture,
            base: sim.as_deref().and_then(|s| s.base_of(r)).map_or(0, |b| b.0),
            level: level.level,
            all_levels: level.all_levels,
            rolls: rolls.get(&r).copied().unwrap_or(0).min(127) as u8,
            hostile: hostile.contains(&r),
            // Where its AI has it first: a script's MoveTo of a resident moves the walker,
            // and the reference's cell can still name where it was (Jeannie May, moved
            // out of her house at Novac, was sent as inside it and hidden on the guest).
            space: residents
                .as_deref()
                .and_then(|res| res.walker_of(r))
                .map(|(space, ..)| match space {
                    fnv_nav::Space::Interior(c) | fnv_nav::Space::World(c) => c,
                })
                .or_else(|| sim.as_deref().map(|s| space_of_ref(&s.world, FormId(r))))
                .unwrap_or(0),
        });
    }
    // Where the host's AI has residents without a visual pose, including in newly
    // loaded cells before their bodies have spawned.
    {
        let drawn: HashSet<u32> = npcs.iter().map(|n| n.reference).collect();
        let undrawn = simulated.into_iter().filter(|u| !drawn.contains(&u.0));
        let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
        for (r, base, space, feet, heading, walking) in undrawn {
            let dead = game.is_some_and(|g| g.is_dead(FormId(r)));
            let level = actor_world.as_deref().map_or(fnv_sim::zones::LevelAt::plain(0), |w| w.level(r));
            let mut flags = if walking { npc_flag::MOVING } else { 0 };
            flags |= if dead { npc_flag::DEAD } else { 0 };
            flags |= if knocked(r) { npc_flag::KNOCKED } else { 0 };
            flags |= if fighters.weapon(r).is_some() && fighters.pitch(r).is_some() { npc_flag::AIMING } else { 0 };
            // One fighting a guest away from the host (`far_combat`): its weapon out.
            let far = coop.far.fighters.get(&r);
            flags |= if far.is_some_and(|f| f.weapon.is_some()) { npc_flag::AIMING } else { 0 };
            // And drawn, a creature too: the guest plays a fighter's attacks only while
            // it is drawn (a far deathclaw stood still there as its blows landed).
            flags |= if far.is_some() && !dead { npc_flag::DRAWN } else { 0 };
            // On the furniture its AI has it on: the crucified at Nipton stay on their
            // crosses on a guest while the host is in the general store (sent
            // as none, they were taken off and put back on at once when it came out).
            let furniture = residents.as_deref().and_then(|res| res.furniture_of(r)).filter(|_| !dead);
            flags |= if furniture.is_some() { npc_flag::SEATED } else { 0 };
            npcs.push(NpcState {
                reference: r,
                feet,
                heading,
                pitch: 0.0,
                flags,
                weapon: fighters.weapon(r).or(far.and_then(|f| f.weapon)).map_or(0, |w| w.0),
                attacks: coop.npc_attacks.get(&r).map_or(0, |n| n.attacks as u8),
                blocks: 0,
                furniture: furniture.unwrap_or(0),
                base: sim.as_deref().and_then(|s| s.base_of(r)).map_or(base, |b| b.0),
                level: level.level,
                all_levels: level.all_levels,
                rolls: rolls.get(&r).copied().unwrap_or(0).min(127) as u8,
                hostile: hostile.contains(&r),
                space: match space {
                    fnv_nav::Space::Interior(c) | fnv_nav::Space::World(c) => c,
                },
            });
        }
    }
    // One the host stopped drawing (gone through a load door, out of the loaded cells)
    // goes on being sent for a while from where its AI has it, so a guest stops drawing
    // it where it was last seen (Benny went through the Tops' elevator door on
    // the host and stood at the elevator on the guest for good).
    let now_secs = time.elapsed_secs();
    let sending: HashSet<u32> = npcs.iter().map(|n| n.reference).collect();
    coop.sent_npcs.retain(|r, since| {
        if sending.contains(r) {
            if since.take().is_some() {
                info!("co-op: {r:08X} drawn here again: its own state goes to the guests");
            }
            return true;
        }
        if since.is_none() {
            info!("co-op: {r:08X} not drawn here: sent from where its AI has it for {NPC_LINGER} s");
        }
        now_secs - *since.get_or_insert(now_secs) < NPC_LINGER
    });
    if let Some(res) = residents.as_deref() {
        for (&r, _) in coop.sent_npcs.iter().filter(|(r, _)| !sending.contains(r)) {
            let Some((space, feet, heading)) = res.walker_of(r) else { continue };
            let dead = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(FormId(r)));
            let level = actor_world.as_deref().map_or(fnv_sim::zones::LevelAt::plain(0), |w| w.level(r));
            // Its furniture as its AI has it, as for the undrawn above.
            let furniture = res.furniture_of(r).filter(|_| !dead);
            npcs.push(NpcState {
                reference: r,
                feet,
                heading,
                pitch: 0.0,
                flags: if dead { npc_flag::DEAD } else if furniture.is_some() { npc_flag::SEATED } else { 0 },
                weapon: 0,
                attacks: coop.npc_attacks.get(&r).map_or(0, |n| n.attacks as u8),
                blocks: 0,
                furniture: furniture.unwrap_or(0),
                base: sim.as_deref().and_then(|s| s.base_of(r)).map_or(0, |b| b.0),
                level: level.level,
                all_levels: level.all_levels,
                rolls: rolls.get(&r).copied().unwrap_or(0).min(127) as u8,
                hostile: false,
                space: match space {
                    fnv_nav::Space::Interior(c) | fnv_nav::Space::World(c) => c,
                },
            });
        }
    }
    for r in sending {
        coop.sent_npcs.insert(r, None);
    }
    // The replication build dresses the guests' NPCs by the change log's Look (the
    // host's worn list, `replication`); two senders could disagree and the NPC would
    // flip between them, so this one stays quiet here.
    link.set_wear(Vec::new());
    if npcs.len().abs_diff(*told) >= 5 || (*told == 0) != npcs.is_empty() {
        *told = npcs.len();
        info!("co-op: sending the guests {} NPCs", npcs.len());
    }
    // The replication build sends them on its compact stream (`replication`).
    // One not drawn here any more is not known to swim or fly; its leg stays as it was.
    let mut states = Vec::new();
    for (&r, acts) in &mut coop.npc_attacks {
        if !moving.contains(&r) {
            acts.moves(false, false);
        }
        states.extend(acts.states(r));
    }
    coop.repl.npc_states = states;
    coop.repl.host_npcs = npcs;
    coop.areas.share_secs += began.elapsed().as_secs_f64();
}

/// A guest's copies of the host's NPCs, made and drawn as the host's game made and draws
/// them (module notes): an actor the host's game created (a dynamic reference: Freeside's
/// thugs, PlaceAtMe'd by a script) is made here under the host's number, of the host's
/// base; and each NPC's leveled picks are read at the host's level with the host's rolls
/// (the picks are seeded by the reference, so the same number, level and rolls pick the
/// same: `fnv_actor::resolve`), and drawn again when that changes what is drawn. Before,
/// a guest rolled its own picks at its own player's level (NPCs that looked different)
/// and never drew the host's created actors [observed: buckallobill, in game, FNV 1.4.0.525].
/// Each is also dressed in what the host's game draws it wearing and holding
/// (`net::Msg::Wear`, `fnv_sim::World::dress_as`): carried items, outfits among them, are
/// rolled from each game's own random numbers, not seeded by the reference, so the same
/// NPC came out in another suit even at the same level.
#[allow(clippy::type_complexity)]
fn follow_looks(
    mut commands: Commands,
    mut coop: ResMut<Coop>,
    (mut script, mut sim, actor_world, mut residents): (Option<ResMut<nvf_play::script::ScriptState>>, Option<ResMut<nvf_play::sim::SimState>>, Option<Res<ActorWorld>>, Option<ResMut<Residents>>),
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
) {
    let coop = &mut *coop;
    let guest = coop.link.as_ref().is_some_and(|l| !l.is_host() && l.id().is_some()) && !at_main_menu(main_menu.as_deref()) && solo.is_some();
    if !guest {
        coop.looks_taken.clear();
        coop.numbered = false;
        coop.wear_heard.clear();
        coop.wear_taken.clear();
        return;
    }
    let (Some(script), Some(sim), Some(aw)) = (script.as_deref_mut(), sim.as_deref_mut(), actor_world.as_deref()) else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    if !coop.numbered {
        sim.world.number_created_from(GUEST_CREATED);
        coop.numbered = true;
        info!("co-op: this game's own created references are numbered from {GUEST_CREATED:#010X}, the host's keep theirs");
    }
    let newest: Vec<NpcState> = coop.npcs.values().filter_map(|t| t.samples.back().map(|&(_, s)| s)).collect();
    let cell = sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell);
    for s in newest {
        let r = FormId(s.reference);
        let key = (s.level, s.all_levels, s.rolls);
        if s.base == 0 || fnv_extender::nvse_data::is_clone_alias(FormId(s.base)) || coop.looks_taken.get(&r.0) == Some(&key) {
            continue;
        }
        let name = rt.game.data.name(FormId(s.base));
        if r.is_dynamic() {
            match sim.world.peek(r).map(|st| st.base) {
                None => {
                    let made = nvf_play::script::with_world(rt, sim, |rt| rt.game.create_as(r, FormId(s.base), cell, s.feet, [0.0, 0.0, s.heading], None));
                    match made {
                        Ok(_) => info!("co-op: {name} {r} made here as the host's game made it"),
                        Err(e) => warn!("co-op: the host's {name} {r} cannot be made here: {e}"),
                    }
                }
                Some(b) if b.0 != s.base => {
                    warn!("co-op: the host's {r} is {name}, this game's own {r} is {}: it is not drawn here", rt.game.data.name(b));
                    continue;
                }
                Some(_) => {}
            }
        }
        // Taken only once it is known here, so one heard before is taken again.
        let Some(base) = sim.base_of(r.0) else { continue };
        coop.looks_taken.insert(r.0, key);
        let drawn = |aw: &ActorWorld| aw.resolve(base.0, r.0).ok().map(|a| (a.npc, a.female, a.race, a.worn));
        let before = drawn(aw);
        let mut changed = false;
        let level = fnv_sim::zones::LevelAt { level: s.level, all_levels: s.all_levels };
        if s.level != 0 && aw.level(r.0) != level {
            // A placed actor's level is the world's (`zones::sync_levels` copies it); a
            // created one is drawn at the display level in both games.
            if !r.is_dynamic() {
                sim.world.set_level(r, level);
            }
            if let Ok(mut l) = aw.levels.lock() {
                l.insert(r.0, level);
            }
            changed = true;
        }
        let rolls = u32::from(s.rolls);
        if aw.rolls.lock().map_or(0, |m| m.get(&r.0).copied().unwrap_or(0)) != rolls {
            if let Ok(mut m) = aw.rolls.lock() {
                m.insert(r.0, rolls);
            }
            rt.game.extra.entry(r).or_default().rolls = rolls;
            changed = true;
        }
        let after = drawn(aw);
        if changed && after != before {
            let again = residents.as_deref_mut().is_some_and(|res| res.redraw(&mut commands, r.0));
            let what = after.as_ref().map_or_else(|| "nothing".to_string(), |a| rt.game.data.name(a.0));
            info!("co-op: {name} {r} takes the host's leveled pick ({what}, level {}, rolls {rolls}){}", s.level, if again { ": drawn again" } else { "" });
        }
    }
    // Dressed as the host's game draws it: the outfits follow the inventory,
    // so it is drawn again in it (`outfits::follow_inventory`).
    let heard: Vec<(u32, Vec<u32>)> = coop.wear_heard.iter().filter(|(r, w)| coop.wear_taken.get(*r) != Some(*w)).map(|(r, w)| (*r, w.clone())).collect();
    for (r, items) in heard {
        let id = FormId(r);
        // An actor the host's game made, not made here yet: later.
        if sim.world.peek(id).is_none() && sim.world.placed.get(id).is_none() {
            continue;
        }
        let ids: Vec<FormId> = items.iter().map(|&i| FormId(i)).collect();
        match sim.world.dress_as(id, &ids) {
            Ok(true) => {
                let worn: Vec<String> = ids.iter().map(|&i| rt.game.data.name(i)).collect();
                info!("co-op: {} {id} dressed as the host's game has it: {}", rt.game.data.name(id), worn.join(", "));
            }
            Ok(false) => {}
            Err(e) => warn!("co-op: {id} cannot be dressed as the host's game has it: {e}"),
        }
        coop.wear_taken.insert(r, items);
    }
}

/// Whether a joining guest's own world logic is held: from the host's welcome
/// (`joining`, `nvf_play::save::KeepSolo`) until the game is first flagged a guest
/// (`seen_guest`; [`follow_npcs`] then turns it off itself), while the link is a guest's.
fn holds_joining_world(joining: bool, seen_guest: bool, link_guest: bool) -> bool {
    joining && !seen_guest && link_guest
}

/// A joining guest runs none of its own world logic from the host's welcome: it is
/// flagged a guest ([`follow_npcs`]) only once its own game was kept
/// (`nvf_play::save::SoloBase`), after the first frame past the loading screen, and that
/// frame ran its own quests [observed: buckallobill, in game, FNV 1.4.0.525: a DLC's
/// start quest moved a joining guest out of its starting cell, so the host's later move
/// left it too far away]. Its triggers are held the same way
/// (`script_trigger::held_for_guest`).
fn hold_joining_world(mut coop: ResMut<Coop>, joining: Option<Res<nvf_play::save::KeepSolo>>, mut script: Option<ResMut<nvf_play::script::ScriptState>>, mut seen_guest: Local<bool>) {
    let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) else { return };
    *seen_guest |= g.coop_guest;
    let hold = holds_joining_world(joining.is_some(), *seen_guest, coop.is_guest());
    if hold {
        if !coop.joining_held {
            info!("replication: joining: this game's own world logic is held until the host's world reaches it");
        }
        coop.joining_held = true;
        g.world_logic_off = true;
    } else if coop.joining_held && !g.coop_guest {
        info!("replication: joining ended before the host's world reached this game: its own world logic runs again");
        coop.joining_held = false;
        g.world_logic_off = false;
    }
}

/// A guest's game following the host's world (module notes): its actors' AI off, its
/// hits on them sent to the host, and its NPCs drawn as the host draws them.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn follow_npcs(
    mut commands: Commands,
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    (mut residents, mut stats, mut script): (Option<ResMut<Residents>>, ResMut<CombatStats>, Option<ResMut<nvf_play::script::ScriptState>>),
    mut actors: Query<(Entity, &RefVisual, Option<&mut WeaponHold>, Option<&mut Locomotion>, Has<Remote>, Has<Dying>, &Transform), (With<crate::limbs::ActorRig>, Without<Puppet>)>,
    mut fighters: ResMut<Fighters>,
    actor_world: Option<Res<ActorWorld>>,
    (mut attacks, mut hits, mut fired, combat, mut changed): (MessageWriter<PlayAttack>, MessageWriter<ActorHit>, MessageWriter<nvf_play::combat::ShotFired>, Option<Res<nvf_play::combat::Combat>>, MessageWriter<nvf_play::RefChanged>),
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    (mut told, mut drift_traced_at): (Local<usize>, Local<HashMap<u32, f32>>),
    (sfx, listener, mut sounds, mut sim, loc, second): (Option<Res<Sfx>>, Option<Res<Player>>, MessageWriter<PlaySound>, Option<ResMut<nvf_play::sim::SimState>>, Option<Res<Location>>, Option<Res<SecondListener>>),
    solo: Option<Res<nvf_play::save::SoloBase>>,
    mut streamed_since: Local<Option<f32>>,
    arm: Option<Res<nvf_play::armwrestle_coop::ArmBodies>>,
) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    // The host's NPCs reach this game once it is kept as the guest's own (module notes).
    let guest = coop.link.as_ref().is_some_and(|l| !l.is_host() && l.id().is_some()) && !at_main_menu(main_menu.as_deref()) && solo.is_some();
    // A guest on its way out (the host ended the lobby, or it chose the main menu) still
    // stands in the host's world while it autosaves and until the main menu is up: it
    // stays a guest's world, running none of its own world logic, scripts or triggers.
    // Before, the link's end made it its own world at once, and its player and the host's
    // ambushers standing in a trigger volume ran the trigger's quest script there
    // [observed: buckallobill, in game, FNV 1.4.0.525].
    let parting = (coop.ended || !matches!(coop.leaving, leave::Leaving::No) || coop.parting) && !at_main_menu(main_menu.as_deref());
    if !guest && parting && coop.ai_was_off.is_some() {
        return;
    }
    let game = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    if !guest {
        // Left the lobby: this game's world is its own again.
        if let Some(was) = coop.ai_was_off.take() {
            coop.parting = false;
            stats.relay = None;
            if let Some(r) = residents.as_deref_mut() {
                r.remote = None;
            }
            if let Some(g) = game {
                g.toggles.actors_ai_off = was;
                g.coop_guest = false;
                g.coop_disarms.clear();
                g.world_logic_off = false;
                g.coop_standing.host_reputation = None;
                g.set_remote_speech(Vec::new(), |_| false);
                g.coop_vitals.clear();
            }
            // What the host's world hid of this one's is back.
            if let Some(sim) = sim.as_deref_mut() {
                for r in coop.hidden.drain() {
                    let _ = sim.world.set_enabled(r, true);
                }
                for (r, was) in coop.presence_was.drain() {
                    let _ = sim.world.set_enabled(r, was);
                }
            }
            coop.presence_was.clear();
            coop.presence = HostPresence::default();
            coop.unheard.clear();
            coop.host_lines = None;
            for (e, v, _, _, marked, _, _) in &mut actors {
                if marked {
                    commands.entity(e).remove::<Remote>();
                    fighters.set_puppet(v.0, None);
                }
            }
            coop.npcs.clear();
            coop.npc_moves.clear();
            coop.npc_limps.clear();
            coop.reactions.clear();
            info!("co-op: this game runs its own NPCs again");
        }
        return;
    }
    let Some(g) = game else { return };
    // Where the host's story put the NPCs around this guest, they are here too.
    let here = loc.as_deref().map(place_of);
    let settled = coop.host_place.filter(|(p, _)| Some(*p) == here).map(|(_, since)| since);
    // The host's disables come before its NPC samples (the Strip crowd the
    // host's scene disabled was enabled here again from the samples sent just before, and
    // 6 of 7 stayed standing): an NPC the host disabled is forgotten here, so the disable
    // below reaches it, and no older sample shows it again until the host enables it.
    for &(r, on) in &coop.presence.fresh {
        if on {
            coop.host_disabled.remove(&r);
        } else {
            coop.host_disabled.insert(r);
            if coop.npcs.remove(&r).is_some() {
                info!("co-op: the host disabled {}: not followed here any more", g.data.name(FormId(r)));
            }
        }
    }
    if let Some(sim) = sim.as_deref_mut() {
        let after = settled.map_or(f32::MIN, |since| since + HOST_SETTLE);
        for r in place_like_host(&mut sim.world, g, &coop.npcs, &coop.host_disabled, after, now) {
            coop.hidden.remove(&r);
            coop.unheard.remove(&r.0);
        }
    }
    // What the host's scripts enabled or disabled, all over its world (module notes); the
    // NPCs the host draws and the actors hidden here are left to the rest.
    if let Some(sim) = sim.as_deref_mut() {
        let (npcs, hidden) = (&coop.npcs, &coop.hidden);
        coop.repl.enabled_heard.retain(|_, at| now - *at < STREAM_WINS);
        let streamed = &coop.repl.enabled_heard;
        let skip = |r: FormId| npcs.contains_key(&r.0) || hidden.contains(&r) || streamed.contains_key(&r.0);
        let fresh = std::mem::take(&mut coop.presence.fresh);
        let mut flipped = follow_presence(&mut sim.world, Flag::Enabled, &fresh, &skip, &mut coop.presence_was);
        if !flipped.is_empty() {
            info!("co-op: {} references enabled or disabled as in the host's world", flipped.len());
        }
        if let Some(host) = coop.presence.whole.take() {
            let own = undo_own_presence(&mut sim.world, Flag::Enabled, &host, &skip, &mut coop.presence_was);
            if !own.is_empty() {
                info!("co-op: {} references this game alone enabled or disabled take the plugins' flags again", own.len());
            }
            flipped.extend(own);
        }
        // Their collision and their enable children's follow, as a script's Enable and
        // Disable here would have them (`nvf_play::RefChanged`): Sunny's bottles, enabled
        // with their marker on the host, were drawn here with no collision body, so a
        // guest's shots went through them to the fence [observed: buckallobill, in game, FNV 1.4.0.525].
        if !flipped.is_empty() {
            for r in with_enable_children(sim.refs, flipped) {
                changed.write(nvf_play::RefChanged::new(r.0));
            }
        }
    }
    // This game's own actors near the host that the host's world does not have: hidden
    // (module notes). Only once the host's NPCs come, and the host has been here a while.
    // Away from the host too (a guest's own save kept the Honest Hearts caravan
    // alive at Northern Passage, dead in Zion in the host's world): round this player,
    // once the host has streamed its actors of this place near here for a while (the
    // undrawn residents round away guests, `share_npcs`), so the host simulates this area.
    let mine = listener.as_deref().map(|p| p.feet);
    let my_space = here.map_or(0, |p| match p {
        Place::Interior(c) | Place::Exterior(c) => c,
    });
    let streamed_here = mine.is_some_and(|me| {
        my_space != 0 && coop.npcs.values().filter_map(|t| t.samples.back()).any(|(_, n)| n.space == my_space && (n.feet[0] - me[0]).hypot(n.feet[1] - me[1]) <= HIDE_REACH)
    });
    let away = settled.is_none() && streamed_here;
    if away {
        streamed_since.get_or_insert(now);
    } else {
        *streamed_since = None;
    }
    let centre = match (settled.filter(|s| now - s >= HIDE_AFTER), coop.host, *streamed_since, mine) {
        (Some(_), Some(host), _, _) => Some(host.feet),
        (None, _, Some(since), Some(me)) if now - since >= HIDE_AFTER => Some(me),
        _ => None,
    };
    match (sim.as_deref_mut(), centre) {
        (Some(sim), Some(centre)) if !coop.npcs.is_empty() => {
            let drawn: Vec<(u32, [f32; 3])> = actors.iter().map(|(_, v, _, _, _, _, t)| (v.0, t.translation.to_array())).collect();
            let heard: HashSet<u32> = coop.npcs.keys().copied().collect();
            let missing = not_in_hosts_world(&drawn, &heard, centre, HIDE_REACH);
            coop.unheard.retain(|r, _| missing.contains(r));
            for r in missing {
                let since = *coop.unheard.entry(r).or_insert(now);
                if now - since < HIDE_AFTER || !coop.hidden.insert(FormId(r)) {
                    continue;
                }
                info!("co-op: {} is not in the host's world here: hidden{}", g.data.name(FormId(r)), if away { " (away from the host)" } else { "" });
                let _ = sim.world.set_enabled(FormId(r), false);
            }
        }
        _ => coop.unheard.clear(),
    }
    // The lines the host's NPCs are saying, as long as each lasts.
    let me = coop.link.as_ref().and_then(|l| l.id());
    let lines = coop.host_lines.as_ref().map_or_else(Vec::new, |(at, lines)| lines_in(lines, now - at, me));
    let npcs = &coop.npcs;
    g.set_remote_speech(lines, |r| npcs.contains_key(&r.0));
    if coop.ai_was_off.is_none() {
        coop.ai_was_off = Some(g.toggles.actors_ai_off);
        stats.relay = Some(Vec::new());
        info!("co-op: the host runs the world: this game's NPCs follow the host's");
    }
    // Kept off (a console `tai` would turn it back on).
    g.toggles.actors_ai_off = true;
    g.coop_guest = true;
    // Replication (phase 4): the host runs the world's logic, this game draws it (held
    // already while joining, [`hold_joining_world`]).
    if !g.world_logic_off || std::mem::take(&mut coop.joining_held) {
        g.world_logic_off = true;
        info!("replication: this guest runs no world logic; the host's world is drawn");
    }
    if let (Some(out), Some(link)) = (stats.relay.as_mut(), coop.link.as_ref()) {
        for h in out.drain(..) {
            // A shot that struck scenery is no hit on anyone: sent as one, the host refused
            // it as a hit on a thing that takes no hits (the Ultra-Luxe's bar counter, 47
            // times in one Beyond the Beef run, 2026-12-01 [observed]).
            let scenery = h.location != HitView::OBJECT && !is_puppet(h.target.0) && sim.as_deref().is_some_and(|s| !s.is_actor(h.target.0));
            // Nor is a shot into a static (a wall, a rock): the host takes object hits only
            // on what can be moved, opened or used (`checks::hit`); 889 were refused in 55
            // co-op pilot chains, 2026-12-01 [observed].
            let static_thing = h.location == HitView::OBJECT
                && sim.as_deref().is_some_and(|s| {
                    use checks::HostWorld as _;
                    checks::SimWorld { sim: s, combat: None, phys: None }.thing(h.target.0).is_some_and(|t| matches!(t.kind, checks::ThingKind::Actor | checks::ThingKind::Other))
                });
            if scenery || static_thing {
                continue;
            }
            info!("co-op: the host gets this game's hit on {} for {:.1}", h.target, h.dealt);
            link.send_hit(hit_view(&h));
        }
    }
    coop.npcs.retain(|_, t| t.samples.back().is_some_and(|(at, _)| now - at < NPC_FORGET));
    let dt = time.delta_secs();
    let poses: HashMap<u32, RemotePose> = coop
        .npcs
        .iter_mut()
        .filter_map(|(&r, t)| {
            // Its furniture as the host has it now (a chair, a bed, a cross: module notes).
            // Not a dead one's: a shopkeeper killed on the host sat down on his chair again
            // on a guest [observed: buckallobill, in game, FNV 1.4.0.525].
            let heard = t.samples.back().map(|(_, s)| s).filter(|s| s.furniture != 0 && !s.has(npc_flag::DEAD)).map(|s| (arm.as_deref().map_or(s.furniture, |a| a.npc_furniture(r, s.furniture)), s.has(npc_flag::SEATED)));
            // A new host's first states (after a load) keep it on the furniture it is on
            // here until it says so too.
            let dead = t.samples.back().is_some_and(|(_, s)| s.has(npc_flag::DEAD));
            let young = !dead && t.first_heard.is_some_and(|f| now - f < NPC_FIRST_HOLD);
            let furniture = furniture_here(heard, young, residents.as_deref().and_then(|res| res.furniture_of(r)));
            let space = t.samples.back().map_or(0, |(_, s)| s.space);
            // Faster than it runs (with room for a run's speed-ups) is a jump: enables and
            // first states were blended from where they were placed at 1165-1399 units/s
            // otherwise [observed: buckallobill, in game, FNV 1.4.0.525].
            let top = residents.as_deref().and_then(|res| res.top_speed(r)).map_or(NPC_JUMP_SPEED, |run| (run * NPC_RUN_ROOM).min(NPC_JUMP_SPEED));
            t.delay = eased_npc_delay(t.delay, t.spacing(), dt, t.fighting(now));
            let pose = t.pose(now - t.delay, top);
            if let (true, Some((feet, _, moving))) = (traced(r), pose) {
                info!("co-op trace: {r:08X} drawn at {now:.3} for {:.3} (top {top:.0}): ({:.0}, {:.0}, {:.0}) moving {moving}", now - t.delay, feet[0], feet[1], feet[2]);
                if drift_traced_at.get(&r).is_none_or(|at| now - at >= 1.0) {
                    let drawn = actors.iter().find(|(_, v, ..)| v.0 == r).map(|(_, _, _, _, _, _, t)| t.translation);
                    if let (Some(drawn), Some((at, newest))) = (drawn, t.samples.back()) {
                        let dist = (drawn.x - newest.feet[0]).hypot(drawn.y - newest.feet[1]);
                        let age = now - at;
                        drift_traced_at.insert(r, now);
                        info!("co-op trace: {r:08X} drift {:.0} units from the host's newest pose ({:.2} s old)", dist, age);
                    }
                }
            }
            let in_air = coop.npc_moves.get_mut(&r).is_some_and(|m| {
                m.drawn_at(now - t.delay);
                m.in_air
            });
            pose.map(|(feet, heading, moving)| (r, RemotePose { feet, heading, moving, furniture, space, in_air }))
        })
        .collect();
    coop.npc_moves.retain(|_, m| !m.walks() && !m.lost(now));
    if poses.len().abs_diff(*told) >= 5 || (*told == 0) != poses.is_empty() {
        *told = poses.len();
        let mut some: Vec<String> = poses.keys().take(8).map(|r| format!("{r:08X}")).collect();
        some.sort();
        info!("co-op: following {} of the host's NPCs ({}...)", poses.len(), some.join(", "));
    }
    if let Some(r) = residents.as_deref_mut() {
        r.remote = Some(poses);
    }
    let mut bodies = HashSet::new();
    for (e, v, hold, lo, marked, dying, _) in &mut actors {
        let r = v.0;
        let Some(t) = coop.npcs.get_mut(&r) else {
            if marked {
                commands.entity(e).remove::<Remote>();
                fighters.set_puppet(r, None);
            }
            continue;
        };
        let Some(&(_, s)) = t.samples.back() else { continue };
        if !marked {
            commands.entity(e).insert(Remote);
        }
        if !dying {
            bodies.insert(r);
        }
        let drawn = s.has(npc_flag::DRAWN);
        if let Some(mut h) = hold {
            if h.drawn != drawn {
                h.drawn = drawn;
            }
        }
        if let Some(mut lo) = lo {
            lo.set_sneaking(s.has(npc_flag::SNEAKING));
            // The host's NPC sets off when its samples say so, with no warning here: its
            // walk starts at once, fading from a standing fade, as a creature's does
            // (Vulpes at Nipton slid at 69 units/s on Idle as his walk-up
            // began on the guest) [design].
            if !lo.blend.set_off_at_once {
                lo.blend.set_off_at_once = true;
            }
        }
        if s.has(npc_flag::DEAD) {
            fighters.set_puppet(r, None);
            continue;
        }
        let weapon = (s.weapon != 0).then_some(FormId(s.weapon));
        let melee = is_melee(actor_world.as_deref(), weapon);
        // A reload keeps its aim up as an attack does: its clip plays only over one
        // (`attack_anims::start`).
        let did = t.acts.next(now, drawn, melee);
        if did.is_some() {
            t.attacked_at = Some(now);
        }
        let sights = s.has(npc_flag::SIGHTS);
        let block_hit = block_pulse(&mut t.blocked, s.blocks, npc_block::COUNT);
        let blocking = drawn && s.blocks & npc_block::BLOCKING != 0;
        let fighting = drawn && (s.has(npc_flag::AIMING) || blocking || t.attacked_at.is_some_and(|at| now - at < AIM_AFTER_ATTACK));
        fighters.set_puppet(r, fighting.then_some(PuppetPose { pitch: s.pitch, weapon, sights, crouched: s.has(npc_flag::SNEAKING), blocking }));
        if fighting && block_hit {
            attacks.write(PlayAttack { actor: r, weapon, melee: true, sights: false, kind: Move::BlockHit, power: None, swing: None });
        }
        if let Some(acts::Did::Reload(round)) = did {
            if traced(r) {
                info!("co-op trace: {r:08X} copy plays a reload{}", if round { "'s next round" } else { "" });
            }
            attacks.write(acts::copied_reload(r, weapon, round));
        }
        if let Some(acts::Did::Attack(told)) = did {
            if traced(r) {
                info!("co-op trace: {r:08X} copy plays {told:?}");
            }
            attacks.write(acts::copied_attack(r, weapon, melee, sights, told, true));
            // Its shot, heard as the host's NPC's is there (no shot is fired here).
            if let Some(snd) = weapon.filter(|_| !melee).and_then(|w| shot_sound(sfx.as_deref(), listener.as_deref(), second.as_deref(), w, s.feet)) {
                sounds.write(snd);
            }
            // And its muzzle flash at its gun's muzzle (`shot_fx`: Boone's shot
            // at Jeannie May showed nothing on the guest). Only the flash: no shot is
            // fired here, the host's hit comes as the host deals it.
            let projectile = weapon.filter(|_| !melee).and_then(|w| combat.as_deref()?.forms.chain(w, None)?.projectile);
            if let (Some(w), Some(projectile)) = (weapon, projectile) {
                let (eye, dir) = shot_ray(s.feet, s.heading, s.pitch);
                fired.write(nvf_play::combat::ShotFired { projectile, weapon: w, shooter: FormId(r), at: Some(eye), dir: Some(dir), mods: 0 });
            }
        }
    }
    // Deaths: dead here too; a body drawn now falls as the host's did (`deaths`).
    for r in follow_deaths(g, sim.as_deref_mut().map(|s| &mut s.world), &coop.npcs) {
        if bodies.contains(&r) {
            hits.write(ActorHit { form_id: r, died: true, knocked_out: false, location: -1, crippled: false, part_crippled: false, torso_crippled: false, by: None, share: 1.0, guard_broken: false, weapon: None });
        }
    }
    // Knockdowns: lying here while the host's lies, getting up when the host's does
    // ([`follow_knockdowns`]).
    for (id, down) in follow_knockdowns(g, &coop.npcs) {
        if down {
            info!("co-op: {} is knocked down in the host's world: down here too", g.data.name(id));
        } else {
            info!("co-op: {} is up in the host's world: gets up here too", g.data.name(id));
        }
    }
}

/// Run `f` with `g.world` swapped for the real `world`, then swap it back: outside
/// `nvf_play::script::with_world`, `rt.game.world` holds a stand-in, not `SimState::world`.
fn in_world<'a, R>(g: &mut fnv_game::Game<'a>, world: &mut fnv_sim::World<'a>, f: impl FnOnce(&mut fnv_game::Game<'a>) -> R) -> R {
    std::mem::swap(&mut g.world, world);
    let r = f(g);
    std::mem::swap(&mut g.world, world);
    r
}

/// A guest's deaths of the host's NPCs (`npcs`) follow the host's: each one dead in the
/// host's newest state and not yet dead here dies here too, with its death item rolled
/// into the real `world` (when given) instead of `g`'s stand-in. Returns those that died.
fn follow_deaths<'a>(g: &mut fnv_game::Game<'a>, mut world: Option<&mut fnv_sim::World<'a>>, npcs: &HashMap<u32, NpcTrack>) -> Vec<u32> {
    let mut died = Vec::new();
    for (&r, t) in npcs {
        let Some(&(_, s)) = t.samples.back() else { continue };
        if !s.has(npc_flag::DEAD) || g.is_dead(FormId(r)) {
            continue;
        }
        // Dead here too, with its body's death item (an animal's parts and hides): without
        // it the body lay empty for the guest.
        if let Some(world) = world.as_deref_mut() {
            in_world(g, world, |g| g.die_as_in_host_game(FormId(r)));
        } else {
            g.die_as_in_host_game(FormId(r));
        }
        died.push(r);
    }
    died
}

/// A guest's knock-downs of the host's NPCs (`npcs`) follow the host's: one the host's
/// newest state has lying (`npc_flag::KNOCKED`) lies here too, held down (this game's own
/// clock would get it up after its time: SetUnconscious's flag holds it), and one lying
/// here that the host's state has up begins to get up; `knockouts.rs` draws the fall and
/// the get-up from the game's knockout. Returned: those knocked down (`true`) and those
/// getting up (`false`) this frame.
///
/// Decided from the host's state and this game's alone, with nothing remembered: a guest
/// that only got an NPC up when it remembered knocking it down left the host's ED-E lying
/// for good once that memory was lost (it was dropped whenever the host's states paused
/// past [`NPC_FORGET`]), looping its knock-down clip as it followed the host along the
/// ground [observed: report R-QDRWBUFL, #6094]. A guest knocks down no NPC of the host's
/// itself (its hits go to the host, `CombatStats::relay`), so whatever lies here and is up
/// on the host gets up, however it came to lie [design].
fn follow_knockdowns(g: &mut fnv_game::Game, npcs: &HashMap<u32, NpcTrack>) -> Vec<(FormId, bool)> {
    let mut changed = Vec::new();
    for (&r, t) in npcs {
        let Some(&(_, s)) = t.samples.back() else { continue };
        let id = FormId(r);
        if g.is_dead(id) || s.has(npc_flag::DEAD) {
            continue;
        }
        let lying = g.knockout(id).is_some_and(|k| k.lying());
        let at = g.time;
        match (s.has(npc_flag::KNOCKED), lying) {
            (true, false) => {
                let e = g.extra.entry(id).or_default();
                e.knocked_out = Some(fnv_game::unconscious::KnockOut { cause: fnv_game::unconscious::Cause::KnockedDown, at, facing_up: None, left_up: None, held: false, rising: None, pushed: false, shove: None });
                e.unconscious = true;
                changed.push((id, true));
            }
            (false, true) => {
                let e = g.extra.entry(id).or_default();
                e.unconscious = false;
                if let Some(k) = e.knocked_out.as_mut() {
                    k.rising = Some(at);
                }
                changed.push((id, false));
            }
            _ => {}
        }
    }
    changed.sort_by_key(|(id, _)| id.0);
    changed
}


/// A shot of `weapon` fired by someone standing at `feet`, heard here: its 3D shoot sound,
/// or its distant one beyond the 3D sound's reach, as `nvf_play::combat` plays an NPC's
/// (a puppet's gun mods are not known: the plain sound).
fn shot_sound(sfx: Option<&Sfx>, listener: Option<&Player>, second: Option<&SecondListener>, weapon: FormId, feet: [f32; 3]) -> Option<PlaySound> {
    let sfx = sfx?;
    let shoot = sfx.forms.weapons.get(&weapon)?.shoot_sounds(false);
    let near_max = shoot.near.and_then(|n| sfx.forms.sounds.get(&n)).map_or(0.0, |n| n.max_distance);
    let at = [feet[0], feet[1], feet[2] + GUN_HEIGHT];
    // From the nearer listener (split screen's player 2 too).
    let distance = listener.map_or(0.0, |p| nvf_play::sfx::heard_distance(p.eye(), second, at));
    let (sound, _) = shoot.heard_at(distance, near_max);
    Some(PlaySound { sound: sound?, at: Some(at) })
}

/// A guest's hours passed with the host's clock: those it went `ahead` (from
/// [`take_clock`]) once they are at least [`CLOCK_JUMP`] and the clock was heard steadily
/// before (`steady`: not the first clock of a join, whose difference is the guest's own
/// save's time), at most [`CLOCK_JUMP_MAX`]. The host's wait or sleep moves
/// the clock (a fast travel does not in a co-op game, `nvf_play::pipboy::data::travel::trip_hours`), and the hours count for every player's effects and Hardcore needs, each
/// on its own character: only the one who slept recovers from sleep (before, a guest's needs never saw the host's hours, and the host's 8 hours slept left a guest's needs where they were [observed: buckallobill, in game, FNV 1.4.0.525])
/// [design: the original has one player; its waits raise the needs hour by hour,
/// `fnv_game::needs`]. A guest's own wait is pulled back by the host's clock and counts
/// once, when it waits (`nvf_play::wait`).
fn guest_hours_passed(ahead: f64, steady: bool) -> Option<f64> {
    (steady && ahead >= CLOCK_JUMP).then_some(ahead.min(CLOCK_JUMP_MAX))
}

/// A forward jump of the host's clock this big (game hours) is time passed for a guest:
/// a quarter hour, 30 s of play at TimeScale 30, well above the drift [`CLOCK_SLACK`]
/// corrects.
const CLOCK_JUMP: f64 = 0.25;
/// At most this much at once (game hours): three days, a long fast travel's worth.
const CLOCK_JUMP_MAX: f64 = 72.0;
/// The host's clock comes this often or more (seconds); a gap longer than this, a
/// guest's next clock is a fresh start, not hours passed.
const CLOCK_STEADY: f32 = 10.0;

/// A guest takes the host's clock when they differ by more than [`CLOCK_SLACK`]. The game
/// hours the guest's clock went forward (negative: back; 0: kept).
fn take_clock(world: &mut fnv_sim::World, c: net::ClockView) -> f64 {
    let Ok(own) = world.calendar() else { return 0.0 };
    // By the date and hour, not GameDaysPassed alone: a script (or the console) can set
    // GameHour without it.
    let same_day = (own.year, own.month, own.day) == (c.year, c.month, c.day);
    let off = if same_day { c.hour - own.hour } else { (c.days_passed - own.days_passed) * 24.0 };
    if same_day && off.abs() <= CLOCK_SLACK && (c.days_passed - own.days_passed).abs() * 24.0 <= CLOCK_SLACK {
        return 0.0;
    }
    if off.abs() >= 0.5 {
        info!("co-op: the host's clock: day {} {:02}:{:02} (this game was {off:+.1} h off)", c.day, c.hour as u32, (c.hour.fract() * 60.0) as u32);
    }
    let cal = fnv_sim::clock::Calendar { year: c.year, month: c.month, day: c.day, hour: c.hour, days_passed: c.days_passed };
    if let Err(e) = world.set_calendar(cal) {
        warn_once!("co-op: cannot take the host's clock: {e}");
        return 0.0;
    }
    f64::from(off)
}

/// A host makes its presence list again at least this often (seconds).
const PRESENCE_REMAKE: f32 = 2.0;
/// A reference's enabled flag the replication stream set is the host's newest for this
/// long (seconds): the presence list, made up to [`PRESENCE_REMAKE`] before and paged at
/// `net::PRESENCE_EVERY`, does not change it in that time.
const STREAM_WINS: f32 = 3.0 * PRESENCE_REMAKE;

/// A guest's view of the host's world's presence (`net::Msg::Presence`), page by page.
#[derive(Default)]
struct HostPresence {
    serial: u32,
    pages: u16,
    got: HashSet<u16>,
    refs: HashSet<u32>,
    /// Flags heard and not yet applied.
    fresh: Vec<(u32, bool)>,
    /// The whole list (every page of one serial), once, for [`undo_own_presence`].
    whole: Option<HashSet<u32>>,
    /// A whole list has come since this was made (the syncing screen waits for one).
    complete: bool,
}

impl HostPresence {
    fn hear(&mut self, serial: u32, page: u16, pages: u16, refs: Vec<(u32, bool)>) {
        if serial != self.serial || pages != self.pages {
            (self.serial, self.pages) = (serial, pages);
            self.got.clear();
            self.refs.clear();
        }
        self.refs.extend(refs.iter().map(|r| r.0));
        self.fresh.extend(refs);
        if self.got.insert(page) && self.got.len() == pages as usize {
            self.complete = true;
            self.whole = Some(self.refs.clone());
        }
    }
}

/// The flag a host's list carries (`net::LIST_ENABLED`, `net::LIST_OPEN`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flag {
    /// A reference's own enabled flag (its enable parent's is resolved apart).
    Enabled,
    /// A door's open flag (a door that opens in place: a load door has none).
    Open,
}

impl Flag {
    /// A placed reference's flag as its plugin gives it; `None` for what takes no part
    /// in the list (the player, references made at run time, unknown ones, load doors).
    fn authored(self, world: &fnv_sim::World, r: FormId) -> Option<bool> {
        if r == FormId::PLAYER_REF || r.0 >= 0xFF00_0000 {
            return None;
        }
        let p = world.placed.get(r)?;
        match self {
            Flag::Enabled => Some(!p.initially_disabled()),
            Flag::Open => p.teleport.is_none().then_some(p.open_by_default),
        }
    }

    fn of(self, st: &fnv_sim::world::RefState) -> bool {
        match self {
            Flag::Enabled => st.enabled(),
            Flag::Open => st.open,
        }
    }

    fn set(self, world: &mut fnv_sim::World, r: FormId, on: bool) {
        match self {
            Flag::Enabled => {
                let _ = world.set_enabled(r, on);
            }
            Flag::Open => {
                if let Ok(st) = world.get(r) {
                    st.open = on;
                }
            }
        }
    }
}

/// A host's list (module notes): each placed reference whose `flag` differs from its
/// plugin's, with the flag, in FormID order.
fn presence_of(world: &fnv_sim::World, flag: Flag) -> Vec<(u32, bool)> {
    world.changed().filter(|(r, st)| flag.authored(world, *r).is_some_and(|a| a != flag.of(st))).map(|(r, st)| (r.0, flag.of(st))).collect()
}

/// Each reference that is some placed reference's enable parent, with the references that
/// follow it. Read once from the game's table (it is the same all run); a test's own table
/// is read each time.
fn enable_children(placed: &fnv_sim::refs::RefTable) -> std::borrow::Cow<'static, HashMap<FormId, Vec<FormId>>> {
    fn children_of(placed: &fnv_sim::refs::RefTable) -> HashMap<FormId, Vec<FormId>> {
        let mut children: HashMap<FormId, Vec<FormId>> = HashMap::new();
        for (id, p) in &placed.refs {
            if let Some(ep) = p.enable_parent {
                children.entry(ep.reference).or_default().push(*id);
            }
        }
        children
    }
    static GAME: std::sync::OnceLock<(usize, HashMap<FormId, Vec<FormId>>)> = std::sync::OnceLock::new();
    let key = placed as *const _ as usize;
    match GAME.get_or_init(|| (key, children_of(placed))) {
        (k, c) if *k == key => std::borrow::Cow::Borrowed(c),
        _ => std::borrow::Cow::Owned(children_of(placed)),
    }
}

/// `refs` and every reference that follows one of them as its enable parent, or follows
/// one of those in turn: what an Enable or Disable of `refs` changes.
fn with_enable_children(placed: &fnv_sim::refs::RefTable, refs: Vec<FormId>) -> Vec<FormId> {
    let children = enable_children(placed);
    let mut seen: HashSet<FormId> = refs.iter().copied().collect();
    let mut out = refs.clone();
    let mut todo = refs;
    while let Some(p) = todo.pop() {
        for &c in children.get(&p).map_or(&[][..], |v| v.as_slice()) {
            if seen.insert(c) {
                out.push(c);
                todo.push(c);
            }
        }
    }
    out
}

/// Whether a reference that follows `parent` as its enable parent, or follows one of
/// those in turn, is `near` (`children`: [`enable_children`]). A parent placed far from
/// what it enables decides whether that is there (Wild Wasteland's enabler, issue #7743).
fn enables_near(children: &HashMap<FormId, Vec<FormId>>, parent: FormId, near: impl Fn(FormId) -> bool) -> bool {
    let Some(first) = children.get(&parent) else { return false };
    let mut seen: HashSet<FormId> = HashSet::from([parent]);
    let mut todo: Vec<FormId> = first.clone();
    while let Some(c) = todo.pop() {
        if !seen.insert(c) {
            continue;
        }
        if near(c) {
            return true;
        }
        if let Some(more) = children.get(&c) {
            todo.extend(more.iter().copied());
        }
    }
    false
}

/// A guest takes the host's flags (`refs`), except for what `skip` holds; what it changes
/// is kept in `was` as it was first. Returns what it changed.
fn follow_presence(world: &mut fnv_sim::World, flag: Flag, refs: &[(u32, bool)], skip: &dyn Fn(FormId) -> bool, was: &mut HashMap<FormId, bool>) -> Vec<FormId> {
    let mut changed = Vec::new();
    for &(r, on) in refs {
        let r = FormId(r);
        if skip(r) || flag.authored(world, r).is_none() {
            continue;
        }
        let Ok(st) = world.get(r) else { continue };
        let now = flag.of(st);
        if now != on {
            was.entry(r).or_insert(now);
            flag.set(world, r, on);
            changed.push(r);
        }
    }
    changed
}

/// A guest with the host's whole list (`host`): what its own game alone changed (not on
/// the list, not in `skip`) takes its plugin's flag again, kept in `was` as it was first.
/// Returns what it changed.
fn undo_own_presence(world: &mut fnv_sim::World, flag: Flag, host: &HashSet<u32>, skip: &dyn Fn(FormId) -> bool, was: &mut HashMap<FormId, bool>) -> Vec<FormId> {
    let own: Vec<(FormId, bool)> = world
        .changed()
        .filter(|(r, _)| !host.contains(&r.0) && !skip(*r))
        .filter_map(|(r, st)| flag.authored(world, r).filter(|a| *a != flag.of(st)).map(|a| (r, a)))
        .collect();
    for &(r, authored) in &own {
        was.entry(r).or_insert(!authored);
        flag.set(world, r, authored);
    }
    own.into_iter().map(|(r, _)| r).collect()
}

/// A host makes its doors' list again this often (seconds); the doors loaded here go at
/// once when they move.
const DOORS_REMAKE: f32 = 0.5;
/// A door this player used is its own this long (seconds): what this game does to it is
/// sent, and the host's list does not undo it before the host has heard.
const DOOR_HELD: f32 = 2.0;

/// A door's open flag here: its state's, or as its plugin places it.
fn door_open(world: &fnv_sim::World, r: FormId) -> Option<bool> {
    world.peek(r).map(|s| s.open).or_else(|| Flag::Open.authored(world, r))
}

/// Doors in co-op (module notes): what others opened or closed is done here; a door
/// loaded here that moved goes to everyone (a guest: only one its player used lately); the
/// host makes its list, a guest follows it.
fn share_doors(
    mut coop: ResMut<Coop>,
    time: Res<Time>,
    doors: Option<Res<nvf_play::doors::Doors>>,
    sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut used: MessageReader<nvf_play::world_sounds::Activated>,
) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    let (Some(link), Some(mut sim)) = (coop.link.as_ref(), sim) else {
        used.clear();
        if coop.link.is_none() && !coop.doors_seen.is_empty() {
            coop.doors_seen.clear();
            coop.door_used.clear();
            coop.doors_in.clear();
            coop.doors_heard = HostPresence::default();
            coop.doors_was.clear();
            coop.doors_made = None;
        }
        return;
    };
    let is_host = link.is_host();
    for u in used.read() {
        coop.door_used.insert(u.reference, now);
    }
    coop.door_used.retain(|_, at| now - *at < DOOR_HELD);
    for (id, r, open) in coop.doors_in.drain(..) {
        let r = FormId(r);
        if door_open(&sim.world, r).is_some_and(|was| was != open) {
            if !is_host {
                coop.doors_was.entry(r).or_insert(!open);
            }
            Flag::Open.set(&mut sim.world, r, open);
            info!("co-op: {} {} door {:#010X}", if id == 0 { "the host".to_string() } else { label(id, &coop.peers.get(&id).map_or(String::new(), |p| p.name.clone())) }, if open { "opened" } else { "closed" }, r.0);
        }
        coop.doors_seen.insert(r.0, open);
    }
    if is_host {
        if coop.doors_made.is_none_or(|at| now - at >= DOORS_REMAKE) {
            coop.doors_made = Some(now);
            // The replication build's change log carries the open flags (`replication`).
        }
    } else {
        let used = &coop.door_used;
        let skip = |r: FormId| used.contains_key(&r.0);
        let fresh = std::mem::take(&mut coop.doors_heard.fresh);
        let mut n = follow_presence(&mut sim.world, Flag::Open, &fresh, &skip, &mut coop.doors_was).len();
        if let Some(host) = coop.doors_heard.whole.take() {
            n += undo_own_presence(&mut sim.world, Flag::Open, &host, &skip, &mut coop.doors_was).len();
        }
        if n > 0 {
            info!("co-op: {n} doors opened or closed as in the host's world");
        }
    }
    // The doors loaded here that moved: this game's own doing (what came from the others
    // is noted as seen above, and what the host's list did is not this player's).
    let Some(doors) = doors else { return };
    for id in doors.ids() {
        let Some(open) = door_open(&sim.world, FormId(id)) else { continue };
        let moved = coop.doors_seen.insert(id, open).is_some_and(|was| was != open);
        if moved && (is_host || coop.door_used.contains_key(&id)) {
            info!("co-op: this {} {} door {id:#010X}: everyone's does", if is_host { "host's world" } else { "player" }, if open { "opened" } else { "closed" });
            link.send_door(id, open);
        }
    }
}

/// Whether an actor's feet are a place: a body just drawn is at the origin until it is
/// put where it stands, and a sample of it then would put the guest's copy there (NPCs
/// revived on a guest stood at (0, 0, 0), enabled on the host that frame) [observed: buckallobill, in game, FNV 1.4.0.525]
/// [hypothesis: no actor stands at the exact origin].
fn feet_placed(feet: [f32; 3]) -> bool {
    feet != [0.0; 3]
}

/// A guest in the host's place: each NPC the host draws, enabled here and put in this
/// cell when the host's story enabled it or moved it (module notes). Only states heard
/// after `after` and lately: the ones before are the place the host left (the host's NPCs
/// there are forgotten only after [`NPC_FORGET`]). Actors the host's scripts made (`FF`
/// references) are this game's own numbers here: left alone. One dead in this game but
/// alive in the host's stands up again (`Game::resurrect`). Returns those it enabled.
fn place_like_host<'a>(world: &mut fnv_sim::World<'a>, g: &mut fnv_game::Game<'a>, npcs: &HashMap<u32, NpcTrack>, host_disabled: &HashSet<u32>, after: f32, now: f32) -> Vec<FormId> {
    let mut enabled = Vec::new();
    let Some(cell) = world.peek(FormId::PLAYER_REF).and_then(|s| s.cell) else { return enabled };
    let player_space = world.placed.world_of(cell);
    for (&r, t) in npcs {
        let Some(&(at, s)) = t.samples.back() else { continue };
        if at < after || now - at > 1.0 || r >= 0xFF00_0000 || s.has(npc_flag::DEAD) || host_disabled.contains(&r) || !feet_placed(s.feet) {
            continue;
        }
        let id = FormId(r);
        let Ok(st) = world.get(id) else { continue };
        if st.deleted() {
            continue;
        }
        if g.is_dead(id) {
            let was = world.peek(id).map(|st| st.pos);
            info!(
                "co-op: {} is alive in the host's world: up again here (the host's sample: feet ({:.0}, {:.0}, {:.0}), space {:08X}; here {})",
                g.data.name(id),
                s.feet[0],
                s.feet[1],
                s.feet[2],
                s.space,
                was.map_or_else(|| "no state".to_string(), |p| format!("at ({:.0}, {:.0}, {:.0})", p[0], p[1], p[2]))
            );
            in_world(g, world, |g| g.coop_revive(id));
            // It stands up where the host has it: its place here may be the corpse's own,
            // or none at all (NPCs dead in the guest's save were revived standing at
            // (0, 0, 0)) [observed: buckallobill, in game, FNV 1.4.0.525]. In this player's space only;
            // another space is left to the rest below.
            let my_space = player_space.map_or(cell.0, |w| w.0);
            if s.space == 0 || s.space == my_space {
                if let Ok(st) = world.get(id) {
                    st.pos = s.feet;
                    st.rot = [0.0, 0.0, s.heading];
                }
            }
        }
        // Shown already, by its own flag or its enable parent's: left as it is. One
        // shown through its enable parent keeps its own flag as the host's does (the
        // parent's change brings it): setting the flag here made every digest find it
        // unlike the host's, which disabled it again and the next sample enabled it
        // (a raid's actors, children of its markers, were sent again every 6-9 s) [observed: buckallobill, in game, FNV 1.4.0.525].
        let shown = world.is_enabled(id).unwrap_or(false);
        let by_parent = world.placed.get(id).is_some_and(|p| p.enable_parent.is_some());
        let enable = !shown && !by_parent;
        let Ok(st_cell) = world.get(id).map(|st| st.cell) else { continue };
        // Where the host has it (`NpcState::space`, protocol 129): another interior than
        // this player's is that interior; this player's space (or none told) is the cell
        // here at its feet. One in another worldspace is left to the drawing
        // (`residents::Core::follow`). Putting every one of them in this player's cell
        // fought the drawing every frame: an NPC gone indoors on the host was put back in
        // the street and taken in again 120 times a second while the guest stood outside
        // [observed: buckallobill, in game, FNV 1.4.0.525].
        let my_space = player_space.map_or(cell.0, |w| w.0);
        let target = if s.space == 0 || s.space == my_space {
            world.placed.exterior_cell_at(cell, s.feet).unwrap_or(cell)
        } else if world.placed.world_grid.contains_key(&FormId(s.space)) {
            if enable {
                let _ = world.set_enabled(id, true);
                enabled.push(id);
                info!("co-op: {id} enabled as in the host's world");
            }
            continue;
        } else {
            FormId(s.space)
        };
        // Elsewhere: another interior, or another worldspace, than where it belongs.
        let elsewhere = st_cell.is_none_or(|c| c != target && ((s.space != 0 && s.space != my_space) || player_space.is_none() || world.placed.world_of(c) != player_space));
        if elsewhere {
            let to = target;
            if let Ok(st) = world.get(id) {
                st.cell = Some(to);
                st.pos = s.feet;
                st.rot = [0.0, 0.0, s.heading];
            }
            g.teleported.insert(id);
        }
        if enable {
            let _ = world.set_enabled(id, true);
            enabled.push(id);
        }
        if enable || elsewhere {
            info!("co-op: {id} {} as in the host's world", match (enable, elsewhere) { (true, true) => "enabled and brought here", (true, false) => "enabled", _ => "brought here" });
        }
    }
    enabled
}

/// Despawn the bodies (actor roots under the world root) of the references in `keep`,
/// except the one each keeps; the bodies despawned. This is the once-a-second sweep and
/// the purge of a player drawn anew; a stray it still finds (a body that is not the
/// puppet kept) is a warning: [`one_body_each`] takes every second body away the frame
/// it appears, so the sweep should find none (#6070).
fn despawn_bodies(commands: &mut Commands, roots: &Query<(Entity, &RefVisual, &ChildOf)>, world_root: Entity, keep: &HashMap<u32, Option<Entity>>) -> HashSet<Entity> {
    if keep.is_empty() {
        return HashSet::new();
    }
    let under_root = roots.iter().filter(|(_, _, parent)| parent.parent() == world_root).map(|(e, v, _)| (e, v.0));
    let gone: HashSet<Entity> = extra_bodies(under_root, keep).into_iter().collect();
    for (e, v, _) in roots.iter().filter(|(e, ..)| gone.contains(e)) {
        if keep.get(&v.0).is_some_and(Option::is_some) {
            warn!("co-op: a body of {:08X} taken away by the sweep (a stray: not its puppet)", v.0);
        } else {
            info!("co-op: a body of {:08X} taken away", v.0);
        }
        commands.entity(e).try_despawn();
    }
    gone
}

/// Of `bodies` (entity, reference), those of a reference in `keep` that are not the body
/// it keeps (`None`: it keeps none), in the order given: the bodies to take away so that
/// each player has one body at most.
fn extra_bodies(bodies: impl IntoIterator<Item = (Entity, u32)>, keep: &HashMap<u32, Option<Entity>>) -> Vec<Entity> {
    bodies.into_iter().filter(|(e, r)| keep.get(r).is_some_and(|k| *k != Some(*e))).map(|(e, _)| e).collect()
}

/// Each other player's references, and the one body it may have here ([`Peer::kept_body`]);
/// a player whose body is not found yet is left out.
fn kept_bodies(peers: &BTreeMap<u8, Peer>) -> HashMap<u32, Option<Entity>> {
    let mut keep = HashMap::new();
    for (&id, p) in peers {
        if let Some(k) = p.kept_body() {
            keep.extend(p.references(id).map(|r| (r, k)));
        }
    }
    keep
}

/// One body per other player, every frame (after [`draw`], its commands applied): any
/// body (an actor's rig, wherever it hangs) of a player's references that is not its
/// puppet is taken away the frame it is seen, not left to the once-a-second sweep, and
/// said as a warning: a second body has a cause to find [design, #6070: the host drew a
/// guest twice, up to minutes, in 25 of 42 sampled hosted sessions of 0.9.1].
fn one_body_each(mut commands: Commands, coop: Res<Coop>, main_menu: Option<Res<nvf_play::main_menu::MainMenu>>, rigs: Query<(Entity, &crate::limbs::ActorRig)>) {
    if coop.peers.is_empty() || at_main_menu(main_menu.as_deref()) {
        return;
    }
    let keep = kept_bodies(&coop.peers);
    if keep.is_empty() {
        return;
    }
    for e in extra_bodies(rigs.iter().map(|(e, r)| (e, r.reference)), &keep) {
        let reference = rigs.get(e).map_or(0, |(_, r)| r.reference);
        warn!("co-op: a second body of {reference:08X} taken away the frame it was seen (not its puppet)");
        commands.entity(e).try_despawn();
    }
}

/// A guest's own actors drawn within `reach` of the host's feet (across the floor) that
/// the host's NPCs (`heard`) do not include: not in the host's world there (module
/// notes). The other players' puppets are not actors of either world.
fn not_in_hosts_world(drawn: &[(u32, [f32; 3])], heard: &HashSet<u32>, host: [f32; 3], reach: f32) -> HashSet<u32> {
    drawn
        .iter()
        .filter(|(r, feet)| !is_puppet(*r) && !heard.contains(r) && (feet[0] - host[0]).hypot(feet[1] - host[1]) <= reach)
        .map(|(r, _)| *r)
        .collect()
}

/// The line the NPC is saying in the host's own conversation, as a line said to the host
/// (the guests hear it from where the NPC stands): the time left is that of the response
/// it is at and of those after it, so a guest's game finds the same response.
fn conversation_line(g: &fnv_game::Game) -> Option<fnv_game::game::Speech> {
    let c = g.dialogue.as_ref()?;
    let line = c.line.as_ref()?;
    let order = g.data.infos.get(&line.info)?.response_order();
    let lengths = g.response_lengths(c.actor, line.info);
    let after: f64 = order.iter().skip(line.response + 1).map(|&r| lengths.get(r).copied().unwrap_or(0.0)).sum();
    let mut s = lines_in(&[net::LineView { speaker: c.actor.0, target: 0, topic: line.topic.0, info: line.info.0, remaining: 1.0, flags: 0, conversation: 0 }], 0.0, None).pop()?;
    s.target = Some(FormId::PLAYER_REF);
    s.remaining = line.remaining.max(0.0) + after;
    s.remote = false;
    Some(s)
}

/// The host's lines as they go to the guests: its player as [`net::LineView::HOST`], a
/// guest's actor (`player`) as that guest; a line by an actor the host's scripts made
/// (a reference no other game has) is not sent, nor a listener of that kind.
fn lines_out(speech: &[fnv_game::game::Speech], player: impl Fn(FormId) -> Option<u8>) -> Vec<net::LineView> {
    let map = |r: FormId| match (r, player(r)) {
        (FormId::PLAYER_REF, _) => Some(net::LineView::HOST),
        (_, Some(id)) => Some(net::LineView::guest(id)),
        (r, None) if r.0 >= 0xFF00_0000 => None,
        (r, None) => Some(r.0),
    };
    use net::LineView as L;
    speech
        .iter()
        .filter(|s| !s.remote)
        // A player's voice (its set's lines and its own grunts) goes to the others by the
        // voice table (`nvf_play::party_quips`), from the speaker's own game, once: a line
        // here with a player as speaker (the host's, or a guest's stand-in here) would be
        // heard twice or from the wrong body.
        .filter(|s| s.speaker != FormId::PLAYER_REF && player(s.speaker).is_none())
        .filter_map(|s| {
            let speaker = map(s.speaker).filter(|r| !is_puppet(*r))?;
            let mut flags = 0;
            for (on, f) in [(s.say_to, L::SAY_TO), (s.greeting, L::GREETING), (s.hello, L::HELLO), (s.force_subtitles, L::FORCE_SUBTITLES), (s.two_d, L::TWO_D)] {
                flags |= if on { f } else { 0 };
            }
            Some(L { speaker, target: s.target.and_then(map).unwrap_or(0), topic: s.topic.0, info: s.info.0, remaining: s.remaining as f32, flags, conversation: s.conversation.unwrap_or(0).min(u16::MAX as u32) as u16 })
        })
        .take(net::LINES_MAX)
        .collect()
}

/// How long after the host's last update (seconds) a line whose time has run out here goes
/// on being said while the host has not taken it off its list: two updates
/// ([`net::LINES_EVERY`]) and a little, for a lost one [design].
const LINE_LINGER: f32 = 0.6;

/// The host's lines as a guest says them, `ago` seconds after they came: each with the
/// time it has left, this player (`me`) for its own id, the others' puppets for theirs.
/// One whose time is up stays, with none left, as long as the host goes on listing it
/// ([`LINE_LINGER`]): the host ends it. A line the host holds at its end (Click to Continue
/// Dialogue, a menu over it) comes with next to no time left in every update; dropped as it
/// ran out, it was said again for one frame at each, four times a second (#9599).
fn lines_in(lines: &[net::LineView], ago: f32, me: Option<u8>) -> Vec<fnv_game::game::Speech> {
    use net::LineView as L;
    let map = |r: u32| if me.is_some_and(|m| r == L::guest(m)) { FormId::PLAYER_REF } else { FormId(r) };
    lines
        .iter()
        .filter(|l| l.remaining - ago > 0.0 || ago < LINE_LINGER)
        .map(|l| fnv_game::game::Speech {
            speaker: map(l.speaker),
            target: (l.target != 0).then(|| map(l.target)),
            topic: FormId(l.topic),
            info: FormId(l.info),
            remaining: (l.remaining - ago).max(0.0) as f64,
            say_to: l.has(L::SAY_TO),
            greeting: l.has(L::GREETING),
            farewell: false,
            conversation: (l.conversation != 0).then_some(l.conversation as u32),
            earlier_topics: Vec::new(),
            hello: l.has(L::HELLO),
            look: fnv_game::game::LineLook::Both,
            response: 0,
            force_subtitles: l.has(L::FORCE_SUBTITLES),
            two_d: l.has(L::TWO_D),
            end_ran: false,
            remote: true,
            leads_on: false,
            through: None,
        })
        .collect()
}

/// The puppets' references (`Peer::references`) whose players have their flashlight on
/// here, for detection to light them as it lights the player (`detection.rs`).
#[derive(Resource, Default, Debug, PartialEq)]
pub struct LitPuppets(pub std::collections::HashSet<u32>);

/// [`PlayerState::pipboy`] of a Pip-Boy that is up (the full one).
const PIPBOY_UP: u8 = 2;

/// The puppets whose players have their Pip-Boy up and are in this place: their arms are
/// raised (`puppet_pipboy.rs`). Not one that is down or lost.
fn peer_pipboys(coop: Res<Coop>, loc: Option<Res<Location>>, out: Option<ResMut<crate::puppet_pipboy::PeerPipboys>>) {
    let Some(mut out) = out else { return };
    let here = loc.as_deref().map(place_of);
    let mut want: Vec<u32> = coop
        .peers
        .iter()
        .filter_map(|(&id, p)| {
            let s = p.samples.back().map(|&(_, s)| s)?;
            (Some(s.place) == here && !p.lost && s.pipboy == PIPBOY_UP && !s.has(flag::DOWN)).then(|| p.reference(id))
        })
        .collect();
    want.sort_unstable();
    if out.0 != want {
        out.0 = want;
    }
}

/// Send this player's queued animated item uses on the optional lane, or discard them
/// outside a co-op session so single player is unchanged.
fn send_uses(coop: Res<Coop>, used: Option<ResMut<crate::puppet_use::LocalUse>>) {
    let Some(mut used) = used else { return };
    let pending = used.drain();
    let Some(link) = coop.link.as_ref() else { return };
    for kind in pending {
        link.send_item_use(kind);
    }
}

/// The items the other players used since the last frame on the optional item-use lane,
/// for their puppets here to eat, drink or inject (`puppet_use.rs`). A peer without a
/// state here, in another place, down or lost shows nothing (and the event is dropped,
/// never replayed later).
fn peer_uses(mut coop: ResMut<Coop>, loc: Option<Res<Location>>, out: Option<ResMut<crate::puppet_use::PeerUses>>) {
    let heard = std::mem::take(&mut coop.uses_heard);
    let Some(mut out) = out else { return };
    let here = loc.as_deref().map(place_of);
    for u in heard {
        let Some(p) = coop.peers.get(&u.player) else { continue };
        let Some(s) = p.samples.back().map(|&(_, s)| s) else { continue };
        if Some(s.place) == here && !p.lost && !s.has(flag::DOWN) {
            out.0.push((p.reference(u.player), u.kind));
        }
    }
}

/// The emote each other player plays, for their puppet here (`emote_play::puppets`): the
/// state their last sample carries, for the players in this place that are neither lost nor
/// down. A player with no emote (`id` 0) is left out, which ends theirs.
fn peer_emotes(coop: Res<Coop>, loc: Option<Res<Location>>, out: Option<ResMut<crate::emote_play::PeerEmotes>>) {
    let Some(mut out) = out else { return };
    let here = loc.as_deref().map(place_of);
    let mut want: Vec<(u32, net::EmoteState)> = coop
        .peers
        .iter()
        .filter_map(|(&id, p)| {
            let s = p.samples.back().map(|&(_, s)| s)?;
            (Some(s.place) == here && !p.lost && !s.has(flag::DOWN) && s.emote.id != 0).then(|| (p.reference(id), s.emote))
        })
        .collect();
    want.sort_unstable_by_key(|(r, _)| *r);
    if out.0 != want {
        out.0 = want;
    }
}

/// Each other player's flashlight, on their puppet where its eyes are (`flashlight.rs`),
/// while it is on and the player is in this place, with their own look
/// (`PlayerState::light`; made again when it changes).
fn peer_lights(
    mut commands: Commands,
    time: Res<Time>,
    coop: Res<Coop>,
    loc: Option<Res<Location>>,
    mut lights: Query<(&mut Transform, &crate::flashlight::PeerFlashlight)>,
    mut lit: Local<HashMap<u8, Entity>>,
    mut puppets: ResMut<LitPuppets>,
) {
    let here = loc.as_deref().map(place_of);
    let now = time.elapsed_secs();
    let mut want = HashMap::new();
    let mut refs = std::collections::HashSet::new();
    for (&id, p) in &coop.peers {
        let (Some((place, feet, yaw, _)), Some(&(_, s))) = (p.pose(now - DELAY), p.samples.back()) else { continue };
        if Some(place) != here || p.lost || s.loading() || !s.has(flag::LIGHT) || s.has(flag::DOWN) {
            continue;
        }
        let eye = [feet[0], feet[1], feet[2] + if s.has(flag::SNEAKING) { nvf_play::player::EYE_HEIGHT * 0.7 } else { nvf_play::player::EYE_HEIGHT }];
        want.insert(id, (crate::flashlight::placement(eye, yaw, s.pitch), s.light));
        refs.extend(p.references(id));
    }
    if puppets.0 != refs {
        puppets.0 = refs;
    }
    lit.retain(|id, e| {
        // Gone, off, or another look (their rows changed): made again below.
        let keep = want.get(id).is_some_and(|(_, look)| lights.get(*e).is_ok_and(|(_, made)| made.1 == *look));
        if !keep {
            if !want.contains_key(id) {
                info!("co-op: player {}'s flashlight is off here", id + 1);
            }
            commands.entity(*e).despawn();
        }
        keep
    });
    for (id, (place, look)) in want {
        match lit.get(&id).copied() {
            Some(e) => {
                if let Ok((mut t, _)) = lights.get_mut(e) {
                    *t = place;
                }
            }
            None => {
                let e = crate::flashlight::peer_light(&mut commands, id, look, place);
                lit.insert(id, e);
            }
        }
    }
}

/// The other players swimming in their own games, and on a guest the host's NPCs swimming in
/// the host's: their bodies here swim too (`swimming.rs`).
fn swimmers(coop: Res<Coop>, mut swim: ResMut<crate::swimming::Swimmers>, mut was: Local<HashMap<u8, bool>>) {
    let mut now: HashSet<u32> = coop.npc_moves.iter().filter(|(r, m)| m.swimming && coop.npcs.contains_key(r)).map(|(&r, _)| r).collect();
    for (&id, p) in coop.peers.iter() {
        let swims = !p.lost && p.samples.back().is_some_and(|(_, s)| s.more & nvf_coop::net::more_flag::SWIMMING != 0);
        if swims {
            now.extend(p.references(id));
        }
        if was.insert(id, swims).unwrap_or(false) != swims {
            info!("co-op: {} {} in its own game", label(id, &p.name), if swims { "swims" } else { "is out of the water" });
        }
    }
    if swim.0 != now {
        swim.0 = now;
    }
}

/// Down, revived and respawned (module notes): this player down, the others' puppets
/// lying down while they are, and reviving one in reach.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn downed(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    (mut script, mut sim): (Option<ResMut<nvf_play::script::ScriptState>>, Option<ResMut<nvf_play::sim::SimState>>),
    player: Option<Res<Player>>,
    loc: Option<Res<Location>>,
    input: nvf_play::bindings::ControlInput,
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
    mut travel: MessageWriter<TravelRequest>,
    mut hits: MessageWriter<ActorHit>,
    mut cam: Option<ResMut<crate::death_cam::DeathCam>>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    (target, mut screen, kit, mut downed_players): (Res<nvf_play::activate::Target>, ResMut<nvf_play::coop_downed::DownedScreen>, Option<Res<nvf_play::coop_mates::ReviveKit>>, Option<ResMut<nvf_play::coop_downed::DownedPlayers>>),
    lobby: Option<Res<nvf_play::lobby_settings::LobbySettings>>,
) {
    let coop = &mut *coop;
    let in_coop = coop.link.is_some();
    if let Some(c) = cam.as_deref_mut().filter(|c| c.downed_in_coop != in_coop) {
        c.downed_in_coop = in_coop;
    }
    // What the downed screen says this frame (set below while this player is down, or
    // revived while the black lifts).
    let mut shown: Option<nvf_play::coop_downed::Downed> = None;
    if cam.as_deref().is_some_and(|c| c.revived_hold()) {
        shown = coop.revived_by.clone().map(|by| nvf_play::coop_downed::Downed::Reviving { by });
    } else if cam.as_deref().is_none_or(|c| !c.down()) {
        coop.revived_by = None;
    }
    let (Some(rt), Some(sim), Some(player), Some(loc)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim.as_deref_mut(), player, loc) else {
        if screen.0 != shown {
            screen.0 = shown;
        }
        return;
    };
    // A co-op game (a lobby hosted or joined): what fnv-game does only in co-op acts
    // only then (`fnv_game::Game::coop_game`).
    rt.game.coop_game = in_coop;
    if !in_coop || at_main_menu(main_menu.as_deref()) {
        coop.downed_at = None;
        if screen.0.is_some() {
            screen.0 = None;
        }
        if let Some(d) = downed_players.as_deref_mut().filter(|d| d.everyone || d.alone) {
            d.everyone = false;
            d.alone = false;
        }
        return;
    }
    let now = time.elapsed_secs();
    let no_kit = nvf_play::coop_mates::ReviveKit(None);
    // The host's lobby row counts for every player (a guest reads the host's value).
    let wait = lobby.as_deref().map_or(RESPAWN_AFTER, |l| l.number("respawn-wait") as f32);
    downed_body(coop, &mut rt.game, sim, &player, &loc, &input, (&target, kit.as_deref().unwrap_or(&no_kit)), &mut corner, &mut travel, &mut hits, &mut shown, (now, wait));
    if screen.0 != shown {
        screen.0 = shown;
    }
    // Who is down, for the progress side (`nvf_play::coop_downed::DownedPlayers`): every
    // player (this one, and each other one down or out of touch), and this one down with
    // no other player up near enough to revive it.
    if let Some(d) = downed_players.as_deref_mut() {
        let me_down = rt.game.is_dead(FormId::PLAYER_REF);
        let everyone = me_down && coop.peers.values().all(|p| p.down || p.lost);
        let alone = me_down && coop.alone_down;
        if d.everyone != everyone || d.alone != alone {
            d.everyone = everyone;
            d.alone = alone;
        }
    }
}

/// Whether the Activate press respawns a downed player now: not on the frame they went down
/// (the downed screen has not been up yet, so the press was for something else, and with a
/// respawn wait of 0 it would take the respawn at once) [design].
fn respawn_taken(just_downed: bool, pressed: bool) -> bool {
    pressed && !just_downed
}

/// [`downed`]'s work once the game runs in a session.
#[allow(clippy::too_many_arguments)]
fn downed_body(
    coop: &mut Coop,
    g: &mut fnv_game::Game<'static>,
    sim: &mut nvf_play::sim::SimState,
    player: &Player,
    loc: &Location,
    input: &nvf_play::bindings::ControlInput,
    (target, kit): (&nvf_play::activate::Target, &nvf_play::coop_mates::ReviveKit),
    corner: &mut Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
    travel: &mut MessageWriter<TravelRequest>,
    hits: &mut MessageWriter<ActorHit>,
    shown: &mut Option<nvf_play::coop_downed::Downed>,
    (now, wait): (f32, f32),
) {
    let here = place_of(loc);
    let mut say = |n: String| {
        info!("co-op: {n}");
        if let Some(c) = corner.as_mut() {
            c.push(n.into());
        }
    };
    // This player's revive that the downed player's game never answered ([`revive`]).
    if let Some(n) = coop.reviving.expire(now) {
        say(n);
    }
    // Players who left while knocked down: the reference is no longer knocked out.
    for r in std::mem::take(&mut coop.unknock) {
        let e = g.extra.entry(FormId(r)).or_default();
        e.unconscious = false;
        e.knocked_out = None;
    }
    // The others' puppets: down, they lie down as the dead do; up, they are drawn anew.
    for (&id, p) in coop.peers.iter_mut() {
        let Some(&(_, s)) = p.samples.back() else { continue };
        let down = s.has(flag::DOWN);
        // A player up is never dead here, whatever happened while it was down.
        if !down && !p.down && g.is_dead(FormId(p.reference(id))) {
            g.extra.entry(FormId(p.reference(id))).or_default().dead = false;
        }
        // Knocked down, not down: its game says its body lies (`flag::LYING`; a duel's loser
        // thrown, a push), so its body lies here too, as a knocked-out actor's does
        // (`knockouts.rs` draws the fall), and gets up here when its own does
        // [observed: buckallobill, in game, FNV 1.4.0.525: the loser's game ragdolled it,
        // the others saw it standing].
        // Not while it is being revived (`revive`): its game keeps saying lying then too.
        let lying = s.has(flag::LYING) && !down && !p.down && p.rising.is_none();
        if lying != p.knocked {
            p.knocked = lying;
            if !lying {
                p.getup_until = now + KNOCK_GETUP_SECS;
            }
            let r = FormId(p.reference(id));
            let at = g.time;
            let e = g.extra.entry(r).or_default();
            if lying {
                e.knocked_out = Some(fnv_game::unconscious::KnockOut { cause: fnv_game::unconscious::Cause::KnockedDown, at, facing_up: None, left_up: None, held: false, rising: None, pushed: false, shove: None });
                e.unconscious = true;
                info!("co-op: {} lies knocked down: its body falls here too", label(id, &p.name));
            } else {
                e.unconscious = false;
                if let Some(k) = e.knocked_out.as_mut().filter(|k| k.lying()) {
                    k.rising = Some(at);
                    info!("co-op: {} gets up from being knocked down: its body gets up here too", label(id, &p.name));
                }
            }
        }
        if down == p.down {
            continue;
        }
        p.down = down;
        let r = p.reference(id);
        g.extra.entry(FormId(r)).or_default().dead = down;
        if down {
            hits.write(ActorHit { form_id: r, died: true, knocked_out: false, location: -1, crippled: false, part_crippled: false, torso_crippled: false, by: None, share: 1.0, guard_broken: false, weapon: None });
            say(trf("{name} is down: go to them and revive them", &[("name", &p.shown_name(id))]));
        } else {
            // Revived: its body gets up from where it lies ([`revive`]); a body this game
            // cannot raise is drawn anew standing there.
            p.rising = Some(revive::Rising::Start { since: now });
            p.body = None;
            say(trf("{name} is back up", &[("name", &p.shown_name(id))]));
        }
    }
    let pressed = input.just_pressed(nvf_play::bindings::Control::Activate);
    // This player.
    if g.is_dead(FormId::PLAYER_REF) {
        let feet = player.feet;
        let alone = !coop.peers.iter().any(|(_, p)| {
            !p.lost && p.samples.back().is_some_and(|&(_, q)| !q.has(flag::DOWN) && q.place == here && (q.feet[0] - feet[0]).hypot(q.feet[1] - feet[1]) <= ALONE_NEAR)
        });
        if alone != coop.alone_down {
            coop.alone_down = alone;
            info!("co-op: down {}", if alone { "with no other player near enough to revive" } else { "with another player near enough to revive" });
        }
        // The frame this player went down: an Activate pressed on it (looting, a door, a
        // revive) was meant for something else, so it cannot take the respawn when the
        // wait is 0 ([`respawn_taken`]).
        let just_downed = coop.downed_at.is_none();
        let since = *coop.downed_at.get_or_insert_with(|| {
            info!("co-op: you are down: another player can revive you with a Stimpak; in {wait:.0} seconds you can respawn");
            now
        });
        if now - since < wait {
            *shown = Some(nvf_play::coop_downed::Downed::Waiting { seconds: (wait - (now - since)).ceil().max(1.0) as u32 });
            return;
        }
        // Beside the nearest player up, else anyone (the host first).
        let dist = |q: &PlayerState| if q.place == here { (q.feet[0] - feet[0]).hypot(q.feet[1] - feet[1]) } else { f32::MAX / 2.0 };
        let target = coop
            .peers
            .iter()
            .filter_map(|(&id, p)| p.samples.back().map(|&(_, q)| (id, p, q)))
            .min_by(|a, b| (a.2.has(flag::DOWN) || a.1.lost, dist(&a.2), a.0).partial_cmp(&(b.2.has(flag::DOWN) || b.1.lost, dist(&b.2), b.0)).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(id, p, q)| (p.shown_name(id), q));
        if !coop.told_respawn {
            coop.told_respawn = true;
            info!("co-op: you can respawn{}", target.as_ref().map_or(String::new(), |(n, _)| format!(" by {n}")));
        }
        *shown = Some(nvf_play::coop_downed::Downed::Ready { by: target.as_ref().map(|(n, _)| n.clone()) });
        if respawn_taken(just_downed, pressed) {
            g.resurrect(FormId::PLAYER_REF, false);
            if let Some((name, q)) = target {
                let (world, interior) = match q.place {
                    Place::Interior(c) => (None, Some(c)),
                    Place::Exterior(w) => (Some(w), None),
                };
                travel.write(TravelRequest(Travel { world, interior, feet: q.feet, heading_deg: q.yaw.to_degrees(), pitch_deg: None }));
                say(trf("You respawned by {name}", &[("name", &name)]));
            } else {
                say(tr("You respawned").into());
            }
            coop.downed_at = None;
            coop.told_respawn = false;
            *shown = None;
        }
        return;
    }
    coop.downed_at = None;
    coop.told_respawn = false;
    coop.alone_down = false;
    // A downed player aimed at where the body lies: the crosshair's "Revive" rollover
    // (`nvf_play::coop_mates`); Activate revives them with a Stimpak.
    let aimed = target.0.as_ref().filter(|t| matches!(t.action, nvf_play::activate::outcome::Action::Revive { .. })).map(|t| t.form_id);
    let near = aimed.and_then(|r| coop.peers.iter().find(|(&id, p)| p.down && !p.lost && p.reference(id) == r)).map(|(&id, p)| (id, p.shown_name(id)));
    let Some((id, name)) = near else {
        coop.revive_offer = None;
        return;
    };
    if coop.revive_offer != Some(id) {
        coop.revive_offer = Some(id);
        info!("co-op: aiming at {name}'s body: Revive");
    }
    if !pressed {
        return;
    }
    // What the revive uses: the crosshair's rollover named it (`ReviveKit`: a Stimpak).
    // It is used, and "You revived" said, only once the downed player's game takes the
    // revive (`take_events`, `Event::ReviveAnswered`; #7747). One waiting: nothing more.
    match coop.reviving.ask(&sim.world, id, &name, kit.0.clone(), now) {
        Ok(()) => {}
        Err(Some(n)) => {
            say(n);
            return;
        }
        Err(None) => return,
    }
    // The co-op perks that go with a revive are the progress side's (piece 3): none here.
    let perks = 0;
    if let Some(link) = coop.link.as_ref() {
        link.send_revive(id, perks);
    }
    info!("co-op: reviving {name}: waiting for their game to take it");
}

/// Where a reference is in this game's world, as [`net::NpcState::space`] tells it: its
/// interior cell, or the worldspace of its exterior cell; 0 when it has no cell.
pub(crate) fn space_of_ref(world: &fnv_sim::World, r: FormId) -> u32 {
    let cell = world.peek(r).and_then(|s| s.cell).or_else(|| world.placed.get(r).and_then(|p| p.cell));
    cell.map_or(0, |c| world.placed.world_of(c).map_or(c.0, |w| w.0))
}

/// Whether `reference` is one of the other players' puppets (never one of the world's).
fn is_puppet(reference: u32) -> bool {
    reference & 0xFFFF_FF00 == PUPPET_REF
}

/// Unlock what another player unlocked: a terminal is hacked, a door or container's lock
/// open. Whether it was still locked here.
fn unlock(sim: &mut nvf_play::sim::SimState, g: &mut fnv_game::Game, r: FormId, terminal: bool) -> bool {
    use fnv_game::terminal::Access;
    if terminal {
        return g.terminals.access.insert(r, Access::Hacked) != Some(Access::Hacked);
    }
    let locked = sim.world.get(r).ok().and_then(|s| s.lock.as_ref()).is_some_and(|l| l.locked);
    let _ = sim.world.unlock(r);
    locked
}

/// Where a shot of an actor standing at `feet`, facing the compass `heading` and looking
/// `pitch` (positive up, as `PlayerState` has it; an NPC's passes its own) leaves, and its way (unit, game space): the eyes' height above
/// the feet, along the look. Only for the flash drawn when no marker is found.
fn shot_ray(feet: [f32; 3], heading: f32, pitch: f32) -> ([f32; 3], [f32; 3]) {
    let (sy, cy) = heading.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    ([feet[0], feet[1], feet[2] + 100.0], [sy * cp, cy * cp, sp])
}

fn puppet_fights(drawn: bool, aiming: bool, blocking: bool, attacked: bool, since_attack: Option<f32>, since_reload: Option<f32>) -> bool {
    drawn && (aiming || blocking || attacked
        || since_attack.is_some_and(|dt| dt < AIM_AFTER_ATTACK)
        || since_reload.is_some_and(|dt| dt < RELOAD_HOLD))
}

/// Make a drawn puppet do what its player's newest state says (module notes). A new
/// attack with a gun gives the gun, for the shot to be heard.
#[allow(clippy::too_many_arguments)]
fn act(
    commands: &mut Commands,
    e: Entity,
    reference: u32,
    p: &mut Peer,
    s: PlayerState,
    now: f32,
    world: Option<&ActorWorld>,
    actors: &mut Query<(&mut Transform, Option<&mut Locomotion>), Without<crate::furniture::OnFurniture>>,
    holds: &mut Query<&mut WeaponHold>,
    dressed: &Query<(Option<&PuppetEquipment>, Has<Puppet>)>,
    fighters: &mut Fighters,
    attacks: &mut MessageWriter<PlayAttack>,
) -> Option<FormId> {
    let weapon = (s.weapon != 0).then_some(FormId(s.weapon));
    let gear = Equipment { worn: s.worn().iter().map(|&w| FormId(w)).collect(), weapon, weapon_mods: 0 };
    if let Ok((worn, marked)) = dressed.get(e) {
        if !marked {
            // Its head is the other player's: it does not turn to look at this one.
            commands.entity(e).insert((Puppet, crate::head_look::NoHeadLook));
        }
        if worn.is_none_or(|w| w.0 != gear) {
            commands.entity(e).insert(PuppetEquipment(gear));
        }
    }
    let drawn = s.has(flag::DRAWN);
    let sneaking = s.has(flag::SNEAKING);
    if let Ok(mut hold) = holds.get_mut(e) {
        if hold.drawn != drawn {
            hold.drawn = drawn;
        }
    }
    if let Ok((_, Some(mut lo))) = actors.get_mut(e) {
        lo.set_sneaking(sneaking);
    }
    let melee = is_melee(world, weapon);
    let gun = weapon.filter(|_| drawn && !melee);
    let (attacked, reloaded) = p.new_actions(s.attacks, s.reloads, gun, now);
    // Its block took a blow since the last state (none played for those before the first).
    let block_hit = block_pulse(&mut p.blocked, s.blocks, u8::MAX);
    let blocking = drawn && s.more & net::more_flag::BLOCKING != 0;
    let fighting = puppet_fights(
        drawn, s.has(flag::AIMING), blocking, attacked,
        p.attacked_at.map(|t| now - t), p.reload_hold.map(|(_, t)| now - t),
    );
    let sights = s.has(flag::SIGHTS);
    // The attack clips play only on an actor with an aim (attack_anims::start).
    fighters.set_puppet(reference, fighting.then_some(PuppetPose { pitch: s.pitch, weapon, sights, crouched: sneaking, blocking }));
    if !fighting {
        return None;
    }
    if block_hit && blocking {
        attacks.write(PlayAttack { actor: reference, weapon, melee: true, sights: false, kind: Move::BlockHit, power: None, swing: None });
    }
    if attacked {
        // Which swing it was, when it told ([`acts`]); else the first of the weapon's own.
        let told = p.told.filter(|(n, k)| *n == s.attacks && k.kind == s.attack_kind).map(|(_, k)| k);
        attacks.write(acts::copied_attack(reference, weapon, melee, sights, told.or(Some(nvf_coop::acts::Attack { kind: s.attack_kind, ..Default::default() })), false));
    }
    if reloaded {
        info!("co-op: stand-in {reference:08X} plays a reload (aiming {})", s.has(flag::AIMING));
        attacks.write(PlayAttack { actor: reference, weapon, melee: false, sights: false, kind: Move::Reload, power: None, swing: None });
    }
    weapon.filter(|_| attacked && !melee)
}

/// The Hellos the host turned away for a wrong or missing secret.
fn hello_secret_drops(stats: &nvf_coop::guard::Stats) -> u64 {
    use nvf_coop::guard::{Kind, Reason};
    stats.dropped.iter().filter(|(k, r, _)| *k == Kind::Hello && *r == Reason::Secret).map(|(_, _, n)| n).sum()
}

/// A player's state as the log shows it: where, the feet rounded, the heading in degrees.
fn state_line(id: u8, s: &PlayerState) -> String {
    let place = match s.place {
        Place::Interior(c) => format!("interior {c:08X}"),
        Place::Exterior(w) => format!("worldspace {w:08X}"),
    };
    let [x, y, z] = s.feet.map(|v| v.round() as i64);
    format!("player {} at {place} feet ({x}, {y}, {z}) yaw {:.0}", id + 1, s.yaw.to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restarted_guests_stand_in_uses_only_the_new_run() {
        let mut coop = Coop::new("Host".into());
        let place = Place::Interior(1);
        let gun = Some(FormId(1));
        let p = coop.peers.entry(1).or_default();
        p.samples.push_back((1.0, PlayerState::at(place, [10.0, 0.0, 0.0], 0.0)));
        p.new_actions(4, 3, gun, 0.0);
        assert_eq!(p.new_actions(5, 4, gun, 1.0), (true, true));
        p.blocked = Some(3);
        p.told = Some((1, Default::default()));

        coop.restart_peer(1, &mut Fighters::default());
        let p = coop.peers.get_mut(&1).unwrap();
        assert!(p.purge);
        assert!(p.drawn_at(1.5).is_none());
        assert!(p.attacked_at.is_none() && p.reload_hold.is_none());
        assert!(p.told.is_none(), "the old run's swing is not the new run's of the same count");

        let after = PlayerState::at(place, [90.0, 0.0, 0.0], 0.0);
        p.samples.push_back((2.0, after));
        assert_eq!(p.drawn_at(1.5), Some((place, after.feet, after.yaw)));
        assert_eq!(p.new_actions(0, 0, gun, 2.0), (false, false));
        assert!(!block_pulse(&mut p.blocked, 0, u8::MAX));
        assert_eq!(p.new_actions(1, 0, gun, 2.1), (true, false));
        assert_eq!(p.new_actions(1, 1, gun, 2.2), (false, true));
        assert_eq!(p.new_actions(1, 1, gun, 2.3), (false, false));
        assert!(block_pulse(&mut p.blocked, 1, u8::MAX));
    }

    #[test]
    fn hip_reload_holds_the_pose_only_for_the_clip() {
        let mut p = Peer::default();
        let gun = Some(FormId(1));
        assert_eq!(p.new_actions(2, 4, gun, 0.0), (false, false));
        assert_eq!(p.reload_hold, None);
        assert_eq!(p.new_actions(2, 5, gun, 1.0), (false, true));
        assert_eq!(p.new_actions(2, 5, gun, 2.0), (false, false));
        let raised = |now: f32| puppet_fights(true, false, false, false, None, p.reload_hold.map(|(_, t)| now - t));
        assert!(raised(1.0));
        assert!(raised(1.0 + RELOAD_HOLD - 0.01));
        assert!(!raised(1.0 + RELOAD_HOLD));
    }

    #[test]
    fn melee_reload_does_not_hold_the_pose() {
        let mut p = Peer::default();
        p.new_actions(0, 0, None, 0.0);
        assert_eq!(p.new_actions(0, 1, None, 1.0), (false, false));
        assert_eq!(p.reload_hold, None);
        assert_eq!(p.new_actions(0, 1, Some(FormId(1)), 2.0), (false, false));
    }

    #[test]
    fn a_reload_hold_ends_on_weapon_change_or_a_visibility_gap() {
        let mut p = Peer::default();
        let gun = Some(FormId(1));
        p.new_actions(0, 0, gun, 0.0);
        assert_eq!(p.new_actions(0, 1, gun, 0.5), (false, true));
        assert_eq!(p.new_actions(0, 1, Some(FormId(2)), 1.0), (false, false));
        assert_eq!(p.reload_hold, None);
        assert_eq!(p.new_actions(0, 2, gun, 1.5), (false, true));
        assert_eq!(p.new_actions(0, 3, None, 2.0), (false, false));
        assert_eq!(p.reload_hold, None);
        assert_eq!(p.new_actions(0, 3, gun, 2.5), (false, false));
        p.undraw();
        assert_eq!(p.new_actions(0, 4, gun, 3.0), (false, false));
        assert_eq!(p.new_actions(0, 5, gun, 3.5), (false, true));
    }

    #[test]
    fn puppet_fights_only_when_drawn() {
        assert!(!puppet_fights(false, true, true, true, Some(0.0), Some(0.0)));
        assert!(puppet_fights(true, true, false, false, None, None));
        assert!(puppet_fights(true, false, true, false, None, None));
        assert!(puppet_fights(true, false, false, true, None, None));
        assert!(puppet_fights(true, false, false, false, Some(0.0), None));
        assert!(!puppet_fights(true, false, false, false, Some(AIM_AFTER_ATTACK), None));
    }

    /// An empty Username joins as "Courier" (#7301): messages about a player name its character.
    #[test]
    fn messages_tell_players_without_a_username_apart() {
        let peer = |character: Option<&str>| Peer { name: "Courier".into(), character: character.map(Into::into), ..Default::default() };
        assert_eq!(peer(Some("Field Scout")).shown_name(1), "Field Scout");
        assert_eq!(peer(Some("Ranger")).shown_name(2), "Ranger");
        assert_eq!(peer(None).shown_name(1), "Courier", "no look yet: the join name");
    }

    /// A guest's run that a load started asks at its host's address first: welcomed there
    /// it is back at once; an address that never answers sends it on to the join by code,
    /// where the host is asked as for any guest.
    #[test]
    fn a_reloaded_guest_goes_back_by_address_and_falls_back_to_the_code() {
        assert_eq!(going_back_step(false, 0.0), GoBack::Wait);
        assert_eq!(going_back_step(false, GO_BACK_FOR - 0.1), GoBack::Wait);
        assert_eq!(going_back_step(true, 0.4), GoBack::Back);
        assert_eq!(going_back_step(false, GO_BACK_FOR), GoBack::ByCode, "no answer: by the code");
        assert_eq!(going_back_step(true, GO_BACK_FOR + 1.0), GoBack::Back, "an answer, however late, is an answer");
    }

    /// The way back goes to the next run through its environment and is read once.
    #[test]
    fn the_way_back_to_the_host_is_handed_to_the_next_run_once() {
        let r = nvf_coop::stack::Resume { host: "203.0.113.7:27015".parse().unwrap(), host_key: [0xAB; 32], v4: Some(50123), v6: None };
        carry_resume(Some(r));
        assert_eq!(carried_resume(), Some(r));
        assert_eq!(carried_resume(), None, "taken out: a later run does not go there by itself");
        carry_resume(Some(r));
        carry_resume(None);
        assert_eq!(carried_resume(), None, "a link with no way back clears an older one");
    }

    /// An Activate pressed on the frame a player goes down (with a respawn wait of 0) must
    /// not respawn them before the downed screen has been up; a later press does.
    #[test]
    fn a_press_on_the_frame_a_player_goes_down_does_not_respawn_them() {
        assert!(!respawn_taken(true, true));
        assert!(!respawn_taken(true, false));
        assert!(!respawn_taken(false, false));
        assert!(respawn_taken(false, true));
    }

    /// #6070: one body per other player. A rig of `reference`, as `actors::spawn_body`
    /// puts on a body's root.
    fn rig(reference: u32) -> crate::limbs::ActorRig {
        crate::limbs::ActorRig { reference, base: PLAYER_BASE, body: PLAYER_BASE, skeleton: String::new(), skel: default(), nodes: Vec::new(), base_scale: 1.0 }
    }

    fn one_body_app(coop: Coop) -> App {
        let mut app = App::new();
        app.insert_resource(coop);
        app.add_systems(Update, one_body_each);
        app
    }

    /// The bodies of `reference` there are, by entity.
    fn bodies_of(app: &mut App, reference: u32) -> Vec<Entity> {
        let mut q = app.world_mut().query::<(Entity, &crate::limbs::ActorRig)>();
        let mut v: Vec<Entity> = q.iter(app.world()).filter(|(_, r)| r.reference == reference).map(|(e, _)| e).collect();
        v.sort();
        v
    }

    fn drawn(root: Entity) -> Peer {
        Peer { spawned: true, root: Some(root), ..Default::default() }
    }

    #[test]
    fn extra_bodies_are_every_body_of_a_player_but_the_one_it_keeps() {
        let (a, b, c, npc) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap(), Entity::from_raw_u32(3).unwrap(), Entity::from_raw_u32(4).unwrap());
        let keep: HashMap<u32, Option<Entity>> = [(PUPPET_REF + 1, Some(b)), (0xFF00_0001, Some(b)), (PUPPET_REF + 2, None)].into();
        // a: an old puppet; c: the world's own body of the stand-in; npc: no player's.
        let bodies = [(a, PUPPET_REF + 1), (b, PUPPET_REF + 1), (c, 0xFF00_0001), (npc, 0x0010_0000), (npc, PUPPET_REF + 3)];
        assert_eq!(extra_bodies(bodies, &keep), vec![a, c]);
        // A player not drawn here keeps none.
        assert_eq!(extra_bodies([(a, PUPPET_REF + 2)], &keep), vec![a]);
        assert!(extra_bodies([(a, PUPPET_REF + 1)], &HashMap::new()).is_empty());
    }

    #[test]
    fn a_player_s_kept_body_is_its_puppet_none_when_undrawn_and_unknown_while_its_body_is_looked_for() {
        let e = Entity::from_raw_u32(7).unwrap();
        assert_eq!(drawn(e).kept_body(), Some(Some(e)));
        let mut p = drawn(e);
        p.undraw();
        assert_eq!(p.kept_body(), Some(None));
        // Spawned, its root not found yet: nothing is taken away for it.
        let looking = Peer { spawned: true, ..Default::default() };
        assert_eq!(looking.kept_body(), None);
        let mut coop = Coop::new("Host".into());
        coop.peers.insert(1, looking);
        assert!(kept_bodies(&coop.peers).is_empty());
    }

    /// Cell change: the puppet drawn anew in the new place; a body of the old place left
    /// behind (one the purge under the world root did not see) goes the frame the new
    /// one is drawn, and only it.
    #[test]
    fn after_a_cell_change_the_old_body_goes_when_the_new_one_is_drawn() {
        let mut app = one_body_app(Coop::new("Host".into()));
        let reference = PUPPET_REF + 1;
        let old = app.world_mut().spawn(rig(reference)).id();
        app.world_mut().resource_mut::<Coop>().peers.insert(1, drawn(old));
        app.update();
        assert_eq!(bodies_of(&mut app, reference), vec![old], "one body: kept");
        // The trip: undrawn, then (the parts read) spawned again in the new place.
        let mut p = app.world_mut().resource_mut::<Coop>().peers.remove(&1).unwrap();
        p.undraw();
        app.world_mut().resource_mut::<Coop>().peers.insert(1, p);
        let new = app.world_mut().spawn(rig(reference)).id();
        {
            let mut coop = app.world_mut().resource_mut::<Coop>();
            let p = coop.peers.get_mut(&1).unwrap();
            (p.spawned, p.root) = (true, Some(new));
        }
        app.update();
        assert_eq!(bodies_of(&mut app, reference), vec![new]);
        // Undrawn and not drawn again yet (not in this place): no body of it at all.
        app.world_mut().resource_mut::<Coop>().peers.get_mut(&1).unwrap().undraw();
        app.update();
        assert!(bodies_of(&mut app, reference).is_empty());
    }

    /// Reconnect: the player leaves (its references are strays for [`draw`]) and joins
    /// again under the same id; a body of its old puppet still there when the new puppet
    /// is drawn is taken away, the new one kept.
    #[test]
    fn after_a_reconnect_only_the_new_puppet_is_left() {
        let mut coop = Coop::new("Host".into());
        let reference = PUPPET_REF + 2;
        coop.peers.insert(2, Peer { actor: Some(FormId(0xFF00_0002)), ..drawn(Entity::PLACEHOLDER) });
        coop.forget_peers();
        assert!(coop.strays.contains(&reference) && coop.strays.contains(&0xFF00_0002), "{:?}", coop.strays);
        let mut app = one_body_app(coop);
        let old = app.world_mut().spawn(rig(reference)).id();
        let new = app.world_mut().spawn(rig(reference)).id();
        app.world_mut().resource_mut::<Coop>().peers.insert(2, drawn(new));
        app.update();
        assert_eq!(bodies_of(&mut app, reference), vec![new]);
        assert!(app.world().get_entity(old).is_err());
    }

    /// Equipment rebuild: the puppet dressed again (`PuppetEquipment` on the same body)
    /// keeps its one body; the host world's own body of the stand-in's reference (a
    /// second body, #6070) goes the frame it is seen, the puppet left dressed.
    #[test]
    fn an_equipment_rebuild_keeps_the_one_body_and_a_second_body_of_the_stand_in_goes() {
        let mut app = one_body_app(Coop::new("Host".into()));
        let actor = 0xFF00_0003;
        let puppet = app.world_mut().spawn((rig(actor), Puppet)).id();
        app.world_mut().resource_mut::<Coop>().peers.insert(3, Peer { actor: Some(FormId(actor)), ..drawn(puppet) });
        app.world_mut().entity_mut(puppet).insert(PuppetEquipment(Equipment { worn: vec![FormId(0x0001_0001)], weapon: None, weapon_mods: 0 }));
        app.update();
        assert_eq!(bodies_of(&mut app, actor), vec![puppet]);
        let second = app.world_mut().spawn(rig(actor)).id();
        assert_eq!(bodies_of(&mut app, actor).len(), 2);
        app.update();
        assert_eq!(bodies_of(&mut app, actor), vec![puppet]);
        assert!(app.world().get::<PuppetEquipment>(puppet).is_some());
        assert!(app.world().get_entity(second).is_err());
        // Another actor's body is none of its business.
        let npc = app.world_mut().spawn(rig(0x0010_0000)).id();
        app.update();
        assert!(app.world().get_entity(npc).is_ok());
    }

    /// At the main menu (no player in the world) nothing is taken away.
    #[test]
    fn at_the_main_menu_no_body_is_taken_away() {
        let mut app = one_body_app(Coop::new("Host".into()));
        let mut menu = nvf_play::main_menu::MainMenu::default();
        menu.open = true;
        app.insert_resource(menu);
        let e = app.world_mut().spawn(rig(PUPPET_REF + 1)).id();
        app.world_mut().resource_mut::<Coop>().peers.insert(1, Peer::default());
        app.update();
        assert!(app.world().get_entity(e).is_ok());
    }

    #[test]
    fn a_shot_leaves_the_eyes_along_the_compass_heading_and_pitch() {
        let (eye, dir) = shot_ray([10.0, 20.0, 30.0], std::f32::consts::FRAC_PI_2, 0.0);
        assert_eq!(eye, [10.0, 20.0, 130.0]);
        assert!((dir[0] - 1.0).abs() < 1e-5 && dir[1].abs() < 1e-5 && dir[2].abs() < 1e-5, "east: {dir:?}");
        let (_, down) = shot_ray([0.0; 3], 0.0, std::f32::consts::FRAC_PI_4);
        assert!(down[2] > 0.7 && down[1] > 0.7, "looking up: {down:?}");
    }

    #[test]
    fn a_block_hit_plays_once_per_count_and_none_for_the_first_state() {
        let mut seen = None;
        assert!(!block_pulse(&mut seen, 7, u8::MAX), "the first state only sets the count");
        assert!(!block_pulse(&mut seen, 7, u8::MAX));
        assert!(block_pulse(&mut seen, 8, u8::MAX), "a blow met the block");
        assert!(!block_pulse(&mut seen, 8, u8::MAX));
        // An NPC's count shares its byte with the blocking bit: holding or dropping a block is no hit.
        let mut npc = None;
        assert!(!block_pulse(&mut npc, npc_block::COUNT, npc_block::COUNT));
        assert!(!block_pulse(&mut npc, npc_block::BLOCKING | npc_block::COUNT, npc_block::COUNT));
        assert!(block_pulse(&mut npc, npc_block::BLOCKING, npc_block::COUNT), "127 wraps to 0");
        assert!(!block_pulse(&mut npc, 0, npc_block::COUNT));
    }

    #[test]
    fn guests_hold_a_guard_only_while_drawn_blocking_and_up() {
        let stand_in = FormId(0xFF00_0812);
        let at = |yaw: f32, flags: u8, more: u8| {
            let mut s = PlayerState::at(Place::Exterior(0xA001), [0.0; 3], yaw);
            s.flags = flags;
            s.more = more;
            (Some(stand_in), Some(s))
        };
        let want = |p| guest_guards(None, std::iter::once(p));
        let g = want(at(std::f32::consts::FRAC_PI_2, flag::DRAWN, net::more_flag::BLOCKING));
        let face = g[&stand_in];
        assert!((face[0] - 1.0).abs() < 1e-5 && face[1].abs() < 1e-5, "facing east: {face:?}");
        assert!(want(at(0.0, flag::DRAWN, 0)).is_empty(), "not blocking");
        assert!(want(at(0.0, 0, net::more_flag::BLOCKING)).is_empty(), "weapon not out");
        assert!(want(at(0.0, flag::DRAWN | flag::DOWN, net::more_flag::BLOCKING)).is_empty(), "down");
        assert!(guest_guards(None, [(None, None), (Some(stand_in), None)].into_iter()).is_empty());
    }

    #[test]
    fn a_guest_holding_a_gun_gets_no_guard_whatever_bit_it_sends() {
        let stand_in = FormId(0xFF00_0812);
        let (gun, blade) = (FormId(0x0A01), FormId(0x0A02));
        let mut world = crate::outfits::tests::appearance_world();
        let mut w = world.actors.weapons.values().next().unwrap().clone();
        w.anim_type = Some("Pistol - Ballistic (1 Hand)".into());
        world.actors.weapons.insert(gun, w.clone());
        w.anim_type = Some("Melee (1 Hand)".into());
        world.actors.weapons.insert(blade, w);
        let holding = |weapon: u32| {
            let mut s = PlayerState::at(Place::Exterior(0xA001), [0.0; 3], 0.0);
            s.flags = flag::DRAWN;
            s.more = net::more_flag::BLOCKING;
            s.weapon = weapon;
            guest_guards(Some(&world), std::iter::once((Some(stand_in), Some(s))))
        };
        assert!(holding(gun.0).is_empty(), "a gun drawn: no melee guard");
        assert!(holding(blade.0).contains_key(&stand_in), "a melee weapon blocks");
        assert!(holding(0).contains_key(&stand_in), "fists block");
    }

    #[test]
    fn an_npc_says_it_blocks_and_counts_the_blows_its_block_took() {
        let mut f = Fighters::default();
        assert_eq!(npc_blocks(&f, 7), 0);
        f.set_puppet(7, Some(PuppetPose { blocking: true, ..PuppetPose::default() }));
        assert_eq!(npc_blocks(&f, 7), npc_block::BLOCKING);
    }

    #[test]
    fn solo_plugin_leaves_coop_idle_until_a_lobby_is_requested() {
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config { host: None, join: None, name: "Solo".into() }));
        let mut coop = app.world_mut().resource_mut::<Coop>();
        assert!(coop.link.is_none() && coop.control.is_none());
        assert!(coop.reaching.is_none() && coop.browse_job.is_none());
        assert!(!coop.online_pending);

        let (port, secret) = coop.host_local(None).expect("an explicit split-screen host");
        let host = coop.link.as_ref().unwrap().local_addr().unwrap();
        assert_eq!(host, std::net::SocketAddr::from(([127, 0, 0, 1], port)));

        let mut guest = Coop::new("Guest".into());
        assert!(guest.link.is_none());
        guest.start_joining(&crate::split::join_text(port, secret));
        assert!(guest.link.as_ref().unwrap().local_addr().unwrap().ip().is_loopback());
        assert!(guest.control.is_none() && coop.control.is_none());
    }

    /// The co-op systems run with a lobby, after one (what it left behind is cleaned up), and
    /// for the perf readout's test aid; a single player game that never had one runs none.
    #[test]
    fn coop_systems_run_only_in_a_run_that_had_a_lobby() {
        assert!(!runs_coop(false, false, false), "single player");
        assert!(runs_coop(true, false, false), "a lobby open, joined or being joined");
        assert!(runs_coop(true, true, false));
        assert!(runs_coop(false, true, false), "after the lobby ended");
        assert!(runs_coop(false, false, true), "the solo perf baseline");
        // The run condition reads the same.
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.insert_resource(Coop::new("Solo".into()));
        assert_eq!(app.world_mut().run_system_once(coop_runs).unwrap(), replication::solo_perf());
        let session = net::Session::host_on(Box::new(NoTransport), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()));
        app.world_mut().resource_mut::<Coop>().link = Some(Link::new(session).unwrap());
        assert!(app.world_mut().run_system_once(coop_runs).unwrap(), "a link set by hand");
    }

    /// Opening a lobby turns the co-op systems on for the rest of the run, closing it
    /// included; a join that fails before any link exists turns nothing on.
    #[test]
    fn a_lobby_turns_the_coop_systems_on_for_the_rest_of_the_run() {
        let mut coop = Coop::new("Courier".into());
        assert!(!coop.session_seen);
        coop.host_local(None).expect("a loopback lobby");
        assert!(coop.session_seen && coop.runs());
        coop.stop_hosting();
        assert!(coop.link.is_none() && coop.runs(), "closed: still on, to clean up after it");
        let mut guest = Coop::new("Guest".into());
        guest.start_joining("anything");
        assert!(guest.link.is_none() && matches!(guest.joining, Joining::Failed(_)));
        assert!(!guest.session_seen, "no link was ever made");
    }

    /// A guest whose host loads a save (#5908): told why it waits, not told the host was
    /// lost as well, and once the host's new run welcomes it back, told so and sent beside
    /// the host again; a later quiet spell is a host lost as ever.
    #[test]
    fn a_guest_waits_for_its_host_loading_a_save_and_goes_beside_it_again() {
        let mut g = Coop::new("Guest".into());
        g.peers.entry(0).or_default().name = "Courier".into();
        g.host_place = Some((Place::Exterior(0x3C), 5.0));
        let told = g.host_event(&Event::HostRestarting).expect("a note");
        assert!(told.contains("Courier") && told.contains("loading a save"), "{told}");
        assert!(g.host_lost && g.host_restarting && !g.ended);
        assert_eq!(g.host_event(&Event::HostLost), None, "said once");
        let back = g.host_event(&Event::HostBack).expect("a note");
        assert!(back.contains("Reconnected to Courier"), "{back}");
        assert!(!g.host_lost && !g.host_restarting && g.trip_again);
        assert!(g.host_place.is_none() && g.host.is_none(), "the new run's place, not the old one's");
        assert_eq!(g.host_event(&Event::HostLost).as_deref(), Some("Lost the host: reconnecting"));
        assert_eq!(g.host_event(&Event::HostBack).as_deref(), Some("Reconnected to the host"));
    }

    /// A host whose new run never comes back after its load: the guest is told the lobby
    /// ended, and why, and leaves as for a host that left (#5908).
    #[test]
    fn a_guest_whose_host_never_comes_back_from_its_load_is_told_the_lobby_ended() {
        let mut g = Coop::new("Guest".into());
        g.host_event(&Event::HostRestarting);
        let why = g.host_event(&Event::HostGone).expect("a note");
        assert!(why.contains("lobby ended") && why.contains("loading the save"), "{why}");
        assert!(g.ended && !g.host_restarting);
        let mut plain = Coop::new("Guest".into());
        assert_eq!(plain.host_event(&Event::HostGone).as_deref(), Some("The host's game has ended"));
    }

    /// The host's side of a load (#5908): its link goes with the guests told it is loading a
    /// save (no goodbye), the lobby is handed off, and the guest's session says so.
    #[test]
    fn a_host_loading_a_save_tells_its_guests_before_its_link_goes() {
        let mut host = Coop::new("Courier".into());
        let (port, secret) = host.host_local(None).expect("a lobby");
        let mut guest = Coop::new("Guest".into());
        guest.start_joining(&crate::split::join_text(port, secret));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while guest.link.as_ref().and_then(|l| l.id()).is_none() {
            assert!(std::time::Instant::now() < deadline, "the guest was never welcomed");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        connect::let_go(&mut host);
        assert!(host.link.is_none() && host.control.is_none() && host.handed_off);
        let mut seen = Vec::new();
        while !seen.contains(&Event::HostRestarting) {
            assert!(std::time::Instant::now() < deadline, "never told: {seen:?}");
            seen.extend(guest.link.as_ref().unwrap().events().into_iter().filter(|e| !matches!(e, Event::State { .. })));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!seen.contains(&Event::HostGone), "no goodbye: {seen:?}");
        let note = guest.host_event(&Event::HostRestarting).expect("a note");
        assert!(note.contains("The host is loading a save"), "{note}");
    }

    /// A lobby a load handed over whose new run cannot host it again: the host's lobby
    /// screen says so, with the reason (#5908).
    #[test]
    fn a_lobby_not_hosted_again_after_a_load_says_so() {
        let mut coop = Coop::new("Courier".into());
        coop.note = Some("Cannot open UDP port 27015".into());
        coop.not_hosted_again();
        let note = coop.note.clone().unwrap_or_default();
        assert!(note.contains("after loading the save") && note.contains("Cannot open UDP port 27015"), "{note}");
        // A lobby that is hosted again keeps its note as it was.
        let mut hosted = Coop::new("Courier".into());
        hosted.host_local(None).expect("a lobby");
        hosted.note = None;
        hosted.not_hosted_again();
        assert!(hosted.note.is_none());
    }

    /// Split screen's lobby for this PC only asks for no online code and says so on the page
    /// (it used to show "(asking for a code...)" for ever); opened to the network it asks;
    /// a lobby on the network with no code yet asks as before. Closing it online again does
    /// nothing while it is not open, and player 2's lobby stays.
    #[test]
    fn split_screens_lobby_shows_no_code_request_until_it_is_opened_online() {
        let mut coop = Coop::new("Courier".into());
        assert_eq!(hosting_of(&coop), Hosting::Off);
        coop.host_local(None).expect("a loopback lobby");
        assert_eq!(hosting_of(&coop), Hosting::Local { note: None });
        coop.close_online(Some("x".into()));
        assert!(coop.local_only() && coop.note.is_none(), "nothing was open online");
        coop.code = Some("K7Q-M2X".into());
        assert_eq!(hosting_of(&coop), Hosting::Open { code: "K7Q-M2X".into(), note: None });
        coop.code = None;
        // A game hosting on the network (not split screen's): asking, as ever.
        let mut net = Coop::new("Courier".into());
        net.link = coop.link.take();
        assert!(!net.local_only());
        assert!(matches!(hosting_of(&net), Hosting::Open { code, .. } if code.contains("asking")));
    }

    /// Split screen's lobby is on this PC's loopback: a guest that has its secret is let in
    /// as an ordinary guest, one that has another is not, and an address off this PC is
    /// never a loopback join (no router port is opened for it).
    #[test]
    fn a_lobby_for_this_pc_admits_the_guest_with_its_secret_and_no_other() {
        let mut host = Coop::new("Host".into());
        let (port, secret) = host.host_local(None).expect("a loopback lobby");
        assert!(host.is_host() && host.local_only());
        assert_eq!(host.host_local(None), Ok((port, secret)), "asked again: the same lobby");
        let waits = |coop: &Coop, secs: u64| {
            for _ in 0..secs * 100 {
                if coop.link.as_ref().is_some_and(|l| l.id().is_some()) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        let mut guest = Coop::new(crate::split::P2_NAME.into());
        guest.start_joining(&crate::split::join_text(port, secret));
        assert_eq!(guest.joining, Joining::Finding);
        assert!(waits(&guest, 5), "the guest with the secret is welcomed");
        assert!(guest.is_guest() && !guest.local_only());
        // Another secret: not let in.
        let mut stranger = Coop::new("Stranger".into());
        stranger.start_joining(&crate::split::join_text(port, secret.wrapping_add(1).max(1)));
        assert!(!waits(&stranger, 1), "a guest without the lobby's secret is never welcomed");
        // Not this PC: never split screen's loopback join (such a code goes to the network
        // join, `connect::guest_link`, with its encryption and checks).
        for off in ["192.168.1.2:47960#ff", "10.0.0.2:47960#1", "127.0.0.1:0#ff", "127.0.0.1:47960#0"] {
            assert_eq!(crate::split::parse_join(off), None, "{off}");
        }
        // Closing the lobby ends the local lobby.
        host.stop_hosting();
        assert!(!host.local_only() && host.link.is_none());
    }

    /// A join carried over a load (#5019): the new run takes the code and password once,
    /// with the syncing screen marked, and a later run joins nothing by itself.
    #[test]
    fn a_join_goes_across_a_load_once() {
        carry_join("NH0-4SB", "wasteland");
        let taken = carried_join();
        let marked = std::env::var_os(SYNC_ENV).is_some();
        std::env::remove_var(SYNC_ENV);
        assert_eq!(taken, Some(("NH0-4SB".into(), "wasteland".into())));
        assert!(marked, "the new run holds the syncing screen");
        assert_eq!(carried_join(), None, "taken once");
    }

    /// The lobby list's quest sharing (docs/design/coop-quest-sync.md §5): the host sees
    /// which questlines each guest sits out.
    #[test]
    fn the_lobby_list_names_the_questlines_a_player_sits_out() {
        use fnv_game::coop_questlines::{bit, index};
        let line = |k: &str| bit(index(k).unwrap());
        assert_eq!(sharing_label(None, 0), "");
        assert_eq!(sharing_label(Some(false), line("house")), " (not sharing quests)");
        assert_eq!(sharing_label(Some(true), 0), " (sharing quests)");
        assert_eq!(sharing_label(Some(true), line("house")), " (sharing quests, sitting out Mr. House)");
        assert_eq!(sharing_label(Some(true), line("house") | line("ncr")), " (sharing quests, sitting out Mr. House, NCR)");
        assert_eq!(sharing_label(Some(true), line("house") | line("ncr") | line("legion") | line("cass")), " (sharing quests, sitting out Mr. House, NCR +2)");
    }

    /// Explicit hosting opens a lobby on the network transport (LAN only here).
    #[test]
    #[cfg_attr(windows, ignore = "wildcard UDP can prompt Windows Firewall")]
    fn hosting_opens_a_network_link() {
        let previous = nvf_coop::prefs::connection();
        nvf_coop::prefs::set_connection(nvf_coop::prefs::Connection::LanOnly);
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config { host: Some(0), join: None, name: "Courier".into() }));
        let coop = app.world().resource::<Coop>();
        // Let LAN-only reach finish before restoring the preference it reads on its thread.
        let reach = coop.reaching.as_ref().unwrap().lock().unwrap().recv_timeout(std::time::Duration::from_secs(2));
        nvf_coop::prefs::set_connection(previous);
        assert!(reach.is_ok());
        assert!(coop.link.as_ref().is_some_and(Link::is_host), "{:?}", coop.note);
        assert!(!coop.online_pending && coop.reaching.is_some(), "LAN only: an address code");
    }

    /// A join from the main menu loads its save only once the host welcomed it.
    #[test]
    fn a_menu_join_loads_only_when_welcomed() {
        assert_eq!(menu_join_step(true, &Joining::Finding), MenuJoin::Wait);
        assert_eq!(menu_join_step(true, &Joining::Found), MenuJoin::Load);
        assert_eq!(menu_join_step(true, &Joining::Idle), MenuJoin::Forget);
        assert_eq!(menu_join_step(true, &Joining::Failed("x".into())), MenuJoin::Forget);
        for j in [Joining::Idle, Joining::Finding, Joining::Found, Joining::Failed("x".into())] {
            assert_eq!(menu_join_step(false, &j), MenuJoin::Wait);
        }
    }

    #[test]
    fn a_welcomed_menu_join_keeps_its_link_until_load_handoff() {
        use bevy::ecs::system::RunSystemOnce;

        let mut coop = Coop::new("Guest".into());
        let code = "127.0.0.1:27015";
        let at = code.parse().unwrap();
        let sockets = nvf_coop::sockets::Sockets::guest(&[at]).unwrap();
        let me = nvf_coop::noise::Identity::generate();
        let token = nvf_coop::stack::token_of(&me.public());
        let (stack, ctl) = nvf_coop::stack::Stack::guest(sockets, me, 0);
        let admission = stack.admission();
        coop.link = Some(Link::new(Session::join_on(Box::new(stack), Box::new(admission), &[at], 0, "Guest", token)).unwrap());
        coop.control = Some(ctl);
        coop.joined_code = Some(code.into());
        coop.joining = Joining::Found;
        let path = std::path::PathBuf::from("menu-save.fos");
        coop.load_on_welcome = Some((path.clone(), code.into(), String::new()));
        let mut app = App::new();
        app.insert_resource(coop)
            .init_resource::<Time<Real>>()
            .init_resource::<LobbyState>()
            .init_resource::<CoopSwitch>()
            .add_message::<LobbyRequest>()
            .add_message::<nvf_play::save::LoadRequest>();
        app.world_mut().run_system_once(lobby).unwrap();

        let coop = app.world().resource::<Coop>();
        assert!(coop.link.is_some() && coop.control.is_some());
        assert_eq!(coop.joining, Joining::Found);
        let mut loads = app.world_mut().resource_mut::<Messages<nvf_play::save::LoadRequest>>();
        assert_eq!(loads.drain().last().map(|r| r.path), Some(path));
    }

    /// Each way a join from the main menu fails: no save loads, and the Join screen says
    /// what to fix.
    #[test]
    fn a_failed_menu_join_loads_nothing_and_says_why() {
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config { host: None, join: None, name: "Courier".into() }));
        let mut coop = app.world_mut().resource_mut::<Coop>();
        let pending = || Some((std::path::PathBuf::from("a.fos"), "code".to_string(), String::new()));
        coop.load_on_welcome = pending();
        coop.start_joining("anything");
        assert_eq!(coop.joining, Joining::Failed("That is not a lobby code: check it with the host.".into()));
        assert_eq!(menu_join_step(coop.load_on_welcome.is_some(), &coop.joining), MenuJoin::Forget);
        for why in [
            "The host runs a different load order: both games need the same plugins in the same order.",
            "Wrong password for this lobby.",
            "The host's lobby is full.",
            "The host turned your request to join away.",
            "No answer from the host: check the code, and that their lobby is open.",
        ] {
            coop.load_on_welcome = pending();
            coop.joining = Joining::Finding;
            connect::online_event(&mut coop, nvf_coop::online::OnlineEvent::Failed(why.into()), &mut Vec::new());
            assert_eq!(coop.joining, Joining::Failed(why.into()));
            assert_eq!(menu_join_step(coop.load_on_welcome.is_some(), &coop.joining), MenuJoin::Forget, "{why}");
        }
    }

    /// #6312: a join a load restarted, refused by the host (another version) while the
    /// player is in the world, says why in the corner, once, with the join screen's words;
    /// with the lobby screen open its page shows it instead.
    #[test]
    fn a_failed_join_from_the_world_says_why_on_screen() {
        let why = "The host runs another version of NVForever (9.9.9): update both games to the same one.";
        let mut coop = Coop::new("Courier".into());
        let mut notes = Vec::new();
        connect::online_event(&mut coop, nvf_coop::online::OnlineEvent::Failed(why.into()), &mut notes);
        assert_eq!(coop.joining, Joining::Failed(why.into()));
        assert_eq!(coop.failure_to_tell(false).as_deref(), Some(why));
        assert_eq!(coop.failure_to_tell(false), None, "told once");
        // The lobby screen open: its Join page shows it.
        connect::online_event(&mut coop, nvf_coop::online::OnlineEvent::Failed(why.into()), &mut notes);
        assert_eq!(coop.failure_to_tell(true), None);
        assert_eq!(coop.failure_to_tell(false), None, "not told later either");
        // The system: a join that failed as the game started (a carried join) reaches the corner.
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config { host: None, join: Some("anything".into()), name: "Courier".into() }));
        app.init_resource::<nvf_play::corner_messages::CornerMessages>();
        app.world_mut().run_system_once(tell_failed_join).unwrap();
        assert_eq!(app.world().resource::<nvf_play::corner_messages::CornerMessages>().waiting(), 1);
        app.world_mut().run_system_once(tell_failed_join).unwrap();
        assert_eq!(app.world().resource::<nvf_play::corner_messages::CornerMessages>().waiting(), 1, "once");
    }

    #[test]
    fn a_bad_code_says_why_without_opening_a_link() {
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config { host: None, join: Some("anything".into()), name: "Courier".into() }));
        let coop = app.world().resource::<Coop>();
        assert!(coop.link.is_none());
        assert_eq!(coop.joining, Joining::Failed("That is not a lobby code: check it with the host.".into()));
    }

    struct NoTransport;
    impl nvf_coop::seam::Transport for NoTransport {
        fn send_to(&self, bytes: &[u8], _to: std::net::SocketAddr) -> std::io::Result<usize> {
            Ok(bytes.len())
        }
        fn recv_from(&mut self, _buf: &mut [u8]) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> {
            Ok(None)
        }
        fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
            Ok("127.0.0.1:1".parse().unwrap())
        }
    }

    /// A host's progress rules go on its link at once, with no world loaded, and again for
    /// the next lobby it opens.
    #[test]
    fn a_hosts_progress_rules_go_on_with_its_link_and_again_for_a_second_lobby() {
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config { host: None, join: None, name: "Courier".into() }));
        let run = |app: &mut App| {
            use bevy::ecs::system::RunSystemOnce;
            app.world_mut().run_system_once(host_progress_rules).unwrap();
        };
        let host = |app: &mut App| {
            let session = net::Session::host_on(Box::new(NoTransport), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()));
            app.world_mut().resource_mut::<Coop>().link = Some(Link::new(session).unwrap());
        };
        run(&mut app);
        assert!(!app.world().resource::<Coop>().rules_set, "no link, no rules");
        host(&mut app);
        run(&mut app);
        assert!(app.world().resource::<Coop>().rules_set, "the rules are on before any world is loaded");
        assert!(!app.world().resource::<Coop>().forms_set, "the forms check still waits for the world");
        app.world_mut().resource_mut::<Coop>().stop_hosting();
        assert!(!app.world().resource::<Coop>().rules_set && !app.world().resource::<Coop>().forms_set);
        host(&mut app);
        run(&mut app);
        assert!(app.world().resource::<Coop>().rules_set, "the second lobby has its rules too");
    }

    /// An app with `peer_lights` and one peer (id 1) in `Place::Exterior(0xA001)`, here.
    fn lights_app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>().init_resource::<LitPuppets>();
        app.insert_resource(Location { world: 0xA001, interior: None });
        app.insert_resource(Coop::new("A".into()));
        app.add_systems(Update, peer_lights);
        app
    }

    fn set_peer(app: &mut App, state: Option<PlayerState>) {
        let mut coop = app.world_mut().resource_mut::<Coop>();
        let peer = coop.peers.entry(1).or_default();
        peer.samples.clear();
        if let Some(s) = state {
            peer.samples.push_back((0.0, s));
        }
    }

    fn lights(app: &mut App) -> Vec<net::LightLook> {
        app.world_mut().query::<&crate::flashlight::PeerFlashlight>().iter(app.world()).map(|p| p.1).collect()
    }

    fn lit(look: net::LightLook) -> PlayerState {
        PlayerState { flags: flag::LIGHT, light: look, ..PlayerState::at(Place::Exterior(0xA001), [0.0, 0.0, 0.0], 0.0) }
    }

    /// The states of a player moving along +x at `speed` units a second from x = 0, one
    /// every send interval for `secs`, each stamped when it came: `late(i)` seconds after
    /// state `i` was sent, and never before the one sent before it.
    fn came(speed: f32, secs: f32, late: impl Fn(usize) -> f32) -> Vec<(f32, PlayerState)> {
        let tick = 1.0 / net::SEND_HZ as f32;
        let mut at = 0.0f32;
        (0..=(secs / tick).round() as usize)
            .map(|i| {
                let sent = i as f32 * tick;
                at = at.max(sent + late(i));
                (at, PlayerState::at(Place::Exterior(0xA001), [speed * sent, 0.0, 0.0], 0.0))
            })
            .collect()
    }

    /// The peer as the host has it at `now`: the states come by then, the newest 16 kept,
    /// as [`take_events`] keeps them.
    fn seen(states: &[(f32, PlayerState)], now: f32) -> Peer {
        let mut p = Peer { samples: states.iter().copied().filter(|(at, _)| *at <= now).collect(), ..Default::default() };
        while p.samples.len() > 16 {
            p.samples.pop_front();
        }
        p
    }

    /// A peer that walked at `speed` for a second over a steady link, as the host has it then.
    fn walked(speed: f32) -> Peer {
        seen(&came(speed, 1.0, |_| 0.0), 1.0)
    }

    /// A stand-in moves its legs only for a player who moves: a shift of a unit or two
    /// between states (at the send rate) is the body settling, a walk or a run is over
    /// [`MOVING_SPEED`].
    #[test]
    fn a_player_standing_still_is_not_moving_but_a_walk_and_a_run_are() {
        let moving = |speed: f32| walked(speed).pose(0.9).unwrap().3;
        assert!(!moving(0.0), "still");
        assert!(!moving(30.0), "30 units a second at the send rate: settling, not walking");
        assert!(moving(100.0), "100 units a second: a walk");
        assert!(moving(50.0), "50 units a second: a sneaking walk");
        assert!(moving(200.0), "200 units a second: a run");
        let at = |x: f32| PlayerState::at(Place::Exterior(0xA001), [x, 0.0, 0.0], 0.0);
        let mut hitch = Peer::default();
        for (t, x) in [(0.0, 0.0), (0.05, 0.0), (0.1, 0.0), (0.105, 0.2), (0.15, 0.2)] {
            hitch.samples.push_back((t, at(x)));
        }
        assert!(!hitch.pose(0.104).unwrap().3, "a hitch puts two states a frame apart: still settling");
        let mut lost = walked(200.0);
        lost.lost = true;
        assert!(!lost.pose(0.9).unwrap().3, "a player the link lost does not run on");
    }

    /// #5532: online, states come late and bunched, and now and then none comes for longer
    /// than [`DELAY`]. Drawn frame by frame at 60 a second, the stand-in's legs still walk
    /// every frame, at about the guest's speed and along its way, not standing and walking
    /// in turn.
    #[test]
    fn a_stand_ins_legs_walk_steadily_over_a_late_and_bunched_link() {
        // Late by 0 to 90 ms, in an order of its own (a fixed sequence: the test repeats).
        let late = |i: usize| ((i * 37 + 11) % 10) as f32 * 0.01;
        for speed in [60.0, 100.0, 300.0] {
            let states = came(speed, 4.0, late);
            let mut frame = 2.0;
            while frame < 3.8 {
                let (p, t) = (seen(&states, frame), frame - DELAY);
                let v = p.motion(t).unwrap_or_else(|| panic!("{speed} units a second: legs standing at {t:.3}"));
                let seen = v[0].hypot(v[1]);
                assert!(seen > speed * 0.6 && seen < speed * 1.5, "{speed} units a second: legs at {seen:.0} at {t:.3}");
                assert!(v[0] > 0.0 && v[1].abs() < 1e-3, "along the guest's way: {v:?}");
                assert!(p.pose(t).unwrap().3);
                frame += 1.0 / 60.0;
            }
        }
    }

    /// A guest who stops: its stand-in's legs stand once its drawn feet have stood for
    /// part of a [`MOTION_WINDOW`], and stay standing.
    #[test]
    fn a_stand_ins_legs_stand_soon_after_the_guest_stops() {
        let tick = 1.0 / net::SEND_HZ as f32;
        let mut p = walked(150.0);
        for i in 1..=10 {
            p.samples.push_back((1.0 + i as f32 * tick, PlayerState::at(Place::Exterior(0xA001), [150.0, 0.0, 0.0], 0.0)));
            while p.samples.len() > 16 {
                p.samples.pop_front();
            }
        }
        assert!(p.motion(0.95).is_some(), "walking just before the stop");
        assert!(p.motion(1.0 + MOTION_WINDOW).is_none(), "standing one window after the stop");
        assert!(p.motion(1.6).is_none());
    }

    /// Put somewhere in the same place (a jump of thousands of units between states), or
    /// carried into another place: no walk or run of its legs.
    #[test]
    fn a_stand_in_put_somewhere_does_not_run_there() {
        let at = |place: Place, x: f32| PlayerState::at(place, [x, 0.0, 0.0], 0.0);
        let here = Place::Exterior(0xA001);
        let mut moved = Peer::default();
        moved.samples.push_back((0.0, at(here, 0.0)));
        moved.samples.push_back((0.05, at(here, 0.0)));
        moved.samples.push_back((0.1, at(here, 5000.0)));
        moved.samples.push_back((0.15, at(here, 5000.0)));
        assert!(moved.motion(0.12).is_none());
        let mut through = Peer::default();
        through.samples.push_back((0.0, at(here, 0.0)));
        through.samples.push_back((0.05, at(here, 10.0)));
        through.samples.push_back((0.1, at(Place::Interior(7), 20.0)));
        through.samples.push_back((0.15, at(Place::Interior(7), 30.0)));
        assert!(through.motion(0.15).is_none());
    }

    /// The legs take the guest's velocity in the body's own axes: a guest facing east who
    /// steps north steps to its left.
    #[test]
    fn a_stand_ins_velocity_is_in_its_bodys_axes() {
        let east = std::f32::consts::FRAC_PI_2;
        let v = crate::nav::body_velocity(Vec2::new(0.0, 100.0), 0.0, 1.0);
        assert!(v[0].abs() < 1e-3 && (v[1] - 100.0).abs() < 1e-3, "facing north, a step north is forward: {v:?}");
        let v = crate::nav::body_velocity(Vec2::new(100.0, 0.0), east, 1.0);
        assert!(v[0].abs() < 1e-3 && (v[1] - 100.0).abs() < 1e-3, "facing east, a step east is forward: {v:?}");
        let v = crate::nav::body_velocity(Vec2::new(0.0, 100.0), east, 2.0);
        assert!((v[0] + 50.0).abs() < 1e-3 && v[1].abs() < 1e-3, "facing east, a step north is to its left, at its own scale: {v:?}");
    }

    /// A runner's hit position is where the guest is, not where its smoothed puppet is
    /// drawn: the drawn pose ([`DELAY`] behind) trails by tens of units at a run.
    #[test]
    fn a_runners_hit_position_leads_its_drawn_pose() {
        let at = |x: f32| PlayerState::at(Place::Exterior(0xA001), [x, 0.0, 0.0], 0.0);
        let mut p = Peer::default();
        // 400 units a second, a state every 50 ms; the newest came at 1.0 s.
        for i in 0..=20 {
            p.samples.push_back((i as f32 * 0.05, at(i as f32 * 20.0)));
        }
        let now = 1.04;
        let drawn = p.pose(now - DELAY).unwrap().1[0];
        let hit = p.hit_feet(now, Place::Exterior(0xA001)).unwrap()[0];
        // The guest, by its own velocity, is at 400 * 1.04.
        assert!((hit - 416.0).abs() < 1.0, "hit {hit}");
        assert!(hit - drawn > 35.0, "the drawn pose trails the hit position by {} units", hit - drawn);
        // A guest that stopped: the newest two states agree, so nothing is carried on.
        p.samples.push_back((1.05, at(400.0)));
        assert!((p.hit_feet(1.1, Place::Exterior(0xA001)).unwrap()[0] - 400.0).abs() < 1e-3);
    }

    /// The lead is capped, never thrown across places, never past a down or a lost link.
    #[test]
    fn the_hit_position_lead_is_capped_and_stops_at_a_place_change_or_down() {
        let at = |x: f32| PlayerState::at(Place::Exterior(0xA001), [x, 0.0, 0.0], 0.0);
        let mut p = Peer::default();
        p.samples.push_back((0.0, at(0.0)));
        p.samples.push_back((0.05, at(20.0)));
        // A second later and no state: no more than HIT_LEAD_MAX of 400 units a second.
        let x = p.hit_feet(1.05, Place::Exterior(0xA001)).unwrap()[0];
        assert!((x - (20.0 + 400.0 * HIT_LEAD_MAX)).abs() < 1e-2, "{x}");
        // A glitched pair is held to the top speed.
        let mut jump = Peer::default();
        jump.samples.push_back((0.0, at(0.0)));
        jump.samples.push_back((0.05, at(5000.0)));
        assert_eq!(jump.hit_feet(0.2, Place::Exterior(0xA001)).unwrap()[0], 5000.0, "a teleport is not carried on");
        let mut moved = Peer::default();
        moved.samples.push_back((0.0, at(0.0)));
        moved.samples.push_back((0.05, PlayerState::at(Place::Interior(7), [20.0, 0.0, 0.0], 0.0)));
        // The delayed place is still the old one: left where it is drawn.
        assert_eq!(moved.hit_feet(0.2, Place::Exterior(0xA001)), None);
        // Once the stand-in is in the new place, the newest state's feet, no lead across it.
        assert_eq!(moved.hit_feet(0.2, Place::Interior(7)).unwrap()[0], 20.0);
        let mut down = Peer::default();
        down.samples.push_back((0.0, at(0.0)));
        down.samples.push_back((0.05, PlayerState { flags: flag::DOWN, ..at(20.0) }));
        assert_eq!(down.hit_feet(0.2, Place::Exterior(0xA001)).unwrap()[0], 20.0);
        let mut lost = Peer::default();
        lost.samples.push_back((0.0, at(0.0)));
        lost.samples.push_back((0.05, at(20.0)));
        lost.lost = true;
        assert_eq!(lost.hit_feet(0.2, Place::Exterior(0xA001)).unwrap()[0], 20.0);
    }

    /// A refused hit is logged with who, what, how much and why.
    #[test]
    fn a_refused_hit_says_who_what_and_why() {
        let hit = net::HitView { target: 0x00AB_C104, dealt: 12.5, weapon: 0x0E37, location: 1, critical: false, power: false, limb: None, flags: 0, ammo: 0, blast: 0, poison: 0, at: None };
        let line = refused_hit_line(1, &hit, "out of reach");
        for part in ["HIT REFUSED", "player 2", "00ABC104", "00000E37", "12.5", "out of reach", "not applied"] {
            assert!(line.contains(part), "{part} in {line}");
        }
    }

    /// A refused hit is logged once a second per reason, as every refusal is, and still counted.
    #[test]
    fn refused_hits_are_counted_and_their_log_is_gated_per_reason() {
        let mut coop = Coop::new("Host".into());
        let hit = net::HitView { target: 1, dealt: 1.0, weapon: 2, location: 1, critical: false, power: false, limb: None, flags: 0, ammo: 0, blast: 0, poison: 0, at: None };
        for i in 0..5 {
            refused_hit(&mut coop, 1, &hit, "out of reach", i as f32 * 0.1);
        }
        assert_eq!(coop.checks.total(), 5);
        assert_eq!(coop.checks.bad.len(), 5);
        // Past a second the same reason logs again.
        assert!(coop.checks.refuse("out of reach", 1.6));
        assert!(!coop.checks.refuse("out of reach", 1.7));
    }

    /// The puppets whose players have their Pip-Boy up are the ones whose arms are raised:
    /// not one that is away, down, lost or has it down.
    #[test]
    fn a_players_pipboy_up_raises_their_puppets_arm_here_only() {
        let mut app = App::new();
        app.init_resource::<crate::puppet_pipboy::PeerPipboys>();
        app.insert_resource(Location { world: 0xA001, interior: None });
        app.insert_resource(Coop::new("A".into()));
        app.add_systems(Update, peer_pipboys);
        let up = PlayerState { pipboy: PIPBOY_UP, ..PlayerState::at(Place::Exterior(0xA001), [0.0; 3], 0.0) };
        let wants = |app: &App| app.world().resource::<crate::puppet_pipboy::PeerPipboys>().0.clone();
        set_peer(&mut app, Some(up));
        app.update();
        assert_eq!(wants(&app), vec![PUPPET_REF + 1], "up and here: raised");
        for not in [
            PlayerState { pipboy: 0, ..up },
            PlayerState { pipboy: 1, ..up },
            PlayerState { place: Place::Exterior(0xB002), ..up },
            PlayerState { flags: flag::DOWN, ..up },
        ] {
            set_peer(&mut app, Some(not));
            app.update();
            assert!(wants(&app).is_empty(), "{not:?}");
        }
        set_peer(&mut app, Some(up));
        app.update();
        app.world_mut().resource_mut::<Coop>().peers.get_mut(&1).unwrap().lost = true;
        app.update();
        assert!(wants(&app).is_empty(), "lost");
    }

    /// A peer's optional-lane item use reaches its puppet once while the peer is here and
    /// up, not before the peer has a state (initial contact), and not while away, down or
    /// lost (dropped rather than replayed later).
    #[test]
    fn a_players_item_use_is_played_once_and_not_when_away_down_or_lost() {
        use nvf_coop::item_use::{use_kind, ItemUse};
        let mut app = App::new();
        app.init_resource::<crate::puppet_use::PeerUses>();
        app.insert_resource(Location { world: 0xA001, interior: None });
        app.insert_resource(Coop::new("A".into()));
        app.add_systems(Update, peer_uses);
        let at = PlayerState::at(Place::Exterior(0xA001), [0.0; 3], 0.0);
        let taken = |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<crate::puppet_use::PeerUses>().0);
        let hear = |app: &mut App, seq, kind| {
            app.world_mut().resource_mut::<Coop>().uses_heard.push(ItemUse { player: 1, seq, kind });
        };
        // Before any PlayerState sample for peer 1 (initial contact): dropped, not replayed.
        hear(&mut app, 0, use_kind::EAT);
        app.update();
        assert!(taken(&mut app).is_empty(), "no state yet: dropped");
        set_peer(&mut app, Some(at));
        app.update();
        assert!(taken(&mut app).is_empty(), "prior use is not replayed when state arrives");
        // Peer here and up: plays once.
        hear(&mut app, 1, use_kind::DRINK);
        app.update();
        app.update();
        assert_eq!(taken(&mut app), vec![(PUPPET_REF + 1, use_kind::DRINK)], "one use, played once");
        // Away: dropped, not replayed when returning here.
        set_peer(&mut app, Some(PlayerState { place: Place::Exterior(0xB002), ..at }));
        hear(&mut app, 2, use_kind::INJECT);
        app.update();
        assert!(taken(&mut app).is_empty(), "used somewhere else");
        set_peer(&mut app, Some(at));
        app.update();
        assert!(taken(&mut app).is_empty(), "coming here shows no use from before");
        // Down: dropped.
        set_peer(&mut app, Some(PlayerState { flags: flag::DOWN, ..at }));
        hear(&mut app, 3, use_kind::INJECT);
        app.update();
        assert!(taken(&mut app).is_empty(), "down");
        // Lost: dropped.
        set_peer(&mut app, Some(at));
        app.world_mut().resource_mut::<Coop>().peers.get_mut(&1).unwrap().lost = true;
        hear(&mut app, 4, use_kind::EAT);
        app.update();
        assert!(taken(&mut app).is_empty(), "lost");
    }

    /// A player's emote reaches their puppet's side (`PeerEmotes`) while they are here and
    /// up, with the state they sent (clip time included), and is gone when they stop.
    #[test]
    fn a_players_emote_goes_to_their_puppet_here_only() {
        let mut app = App::new();
        app.init_resource::<crate::emote_play::PeerEmotes>();
        app.insert_resource(Location { world: 0xA001, interior: None });
        app.insert_resource(Coop::new("A".into()));
        app.add_systems(Update, peer_emotes);
        let sit = net::EmoteState { id: 3, variant: 0, phase: net::emote::STAY, step: 1, t: 2.5 };
        let doing = PlayerState { emote: sit, ..PlayerState::at(Place::Exterior(0xA001), [0.0; 3], 0.0) };
        let wants = |app: &App| app.world().resource::<crate::emote_play::PeerEmotes>().0.clone();
        set_peer(&mut app, Some(doing));
        app.update();
        assert_eq!(wants(&app), vec![(PUPPET_REF + 1, sit)], "here and emoting: sent as it is");
        let later = PlayerState { emote: net::EmoteState { t: 4.0, ..sit }, ..doing };
        set_peer(&mut app, Some(later));
        app.update();
        assert_eq!(wants(&app)[0].1.t, 4.0, "the clip time follows");
        for not in [
            PlayerState { emote: net::EmoteState::default(), ..doing },
            PlayerState { place: Place::Exterior(0xB002), ..doing },
            PlayerState { flags: flag::DOWN, ..doing },
        ] {
            set_peer(&mut app, Some(not));
            app.update();
            assert!(wants(&app).is_empty(), "{not:?}");
        }
        set_peer(&mut app, Some(doing));
        app.update();
        app.world_mut().resource_mut::<Coop>().peers.get_mut(&1).unwrap().lost = true;
        app.update();
        assert!(wants(&app).is_empty(), "lost");
    }

    #[test]
    fn a_players_light_is_on_their_puppet_with_their_look_and_follows_the_state() {
        let mut app = lights_app();
        let green = net::LightLook { kind: net::light_kind::POINT, rgb: [0, 255, 0], shadows: false, ..net::LightLook::default() };
        let yellow = net::LightLook { rgb: [255, 255, 0], outer_deg: 5.0, softness: 0.0, ..net::LightLook::default() };
        // Off: no light, and no puppet lit for detection.
        set_peer(&mut app, Some(PlayerState::at(Place::Exterior(0xA001), [0.0; 3], 0.0)));
        app.update();
        assert!(lights(&mut app).is_empty());
        // On: a light with the look; the puppet is lit for detection.
        set_peer(&mut app, Some(lit(green)));
        app.update();
        assert_eq!(lights(&mut app), vec![green]);
        assert!(app.world().resource::<LitPuppets>().0.contains(&(PUPPET_REF + 1)));
        // The same look again: the same light, not another.
        let before: Vec<Entity> = app.world_mut().query_filtered::<Entity, With<crate::flashlight::PeerFlashlight>>().iter(app.world()).collect();
        app.update();
        let after: Vec<Entity> = app.world_mut().query_filtered::<Entity, With<crate::flashlight::PeerFlashlight>>().iter(app.world()).collect();
        assert_eq!(before, after);
        // A changed look makes it again, with the new one.
        set_peer(&mut app, Some(lit(yellow)));
        app.update();
        assert_eq!(lights(&mut app), vec![yellow]);
        // Away (another place), down, lost or off: gone.
        let away = PlayerState { place: Place::Exterior(0xB002), ..lit(yellow) };
        for gone in [Some(away), Some(PlayerState { flags: flag::LIGHT | flag::DOWN, ..lit(yellow) }), Some(PlayerState::at(Place::Exterior(0xA001), [0.0; 3], 0.0)), None] {
            set_peer(&mut app, Some(lit(yellow)));
            app.update();
            assert_eq!(lights(&mut app).len(), 1);
            set_peer(&mut app, gone);
            app.update();
            assert!(lights(&mut app).is_empty());
            assert!(app.world().resource::<LitPuppets>().0.is_empty());
        }
        set_peer(&mut app, Some(lit(yellow)));
        app.update();
        app.world_mut().resource_mut::<Coop>().peers.get_mut(&1).unwrap().lost = true;
        app.update();
        assert!(lights(&mut app).is_empty(), "a lost player's light is gone");
        app.world_mut().resource_mut::<Coop>().peers.clear();
        app.update();
        assert!(lights(&mut app).is_empty(), "a player who left");
    }

    /// A guest behind a loading screen (a fast travel) is out of the place it was last seen
    /// in at once: no light there, not "here" for the maps and name tags, and its stand-in's
    /// map head is refused as a trip's end; its next normal state brings it back.
    #[test]
    fn a_guest_behind_a_loading_screen_leaves_the_place_it_was_seen_in() {
        let mut app = lights_app();
        let here = Place::Exterior(0xA001);
        let on = lit(net::LightLook::default());
        let mate = |app: &App| mate_of(1, &app.world().resource::<Coop>().peers[&1], here).expect("a state");
        set_peer(&mut app, Some(on));
        app.update();
        assert_eq!(lights(&mut app).len(), 1);
        assert!(mate(&app).here && !mate(&app).loading);
        // The same state, marked as loading: gone from here.
        set_peer(&mut app, Some(PlayerState { more: net::more_flag::LOADING, ..on }));
        app.update();
        assert!(lights(&mut app).is_empty(), "its light is gone");
        let m = mate(&app);
        assert!(!m.here && m.loading, "not here, loading: {m:?}");
        // Its first state after the load: back (here again, or wherever it landed).
        set_peer(&mut app, Some(PlayerState::at(here, [5.0, 5.0, 0.0], 0.0)));
        app.update();
        assert!(mate(&app).here && !mate(&app).loading);
        // In a fight, or with travel to it turned off: marked so the maps refuse a trip to it.
        set_peer(&mut app, Some(PlayerState { more: net::more_flag::COMBAT | net::more_flag::NO_TRAVEL, ..on }));
        let m = mate(&app);
        assert!(m.combat && m.no_travel && m.here);
        // An interior, a worldspace.
        set_peer(&mut app, Some(PlayerState::at(Place::Interior(0x77), [0.0; 3], 0.0)));
        let m = mate(&app);
        assert_eq!((m.interior, m.world), (Some(0x77), 0));
        set_peer(&mut app, Some(PlayerState::at(here, [0.0; 3], 0.0)));
        assert_eq!((mate(&app).interior, mate(&app).world), (None, 0xA001));
        // The flag is its own bit, clear of the ones in use.
        assert!(PlayerState { more: net::more_flag::LOADING, ..on }.loading() && !on.loading());
        assert_eq!(net::more_flag::LOADING & (net::more_flag::SWIMMING | net::more_flag::COMBAT | net::more_flag::NO_TRAVEL), 0);
    }

    /// A guest behind a loading screen is no guest for the host's checks, and one that stays
    /// there past the cap is held as out of touch until a state without the mark comes.
    #[test]
    fn a_guest_stuck_behind_a_loading_screen_is_refused_then_held_as_lost() {
        let mut app = lights_app();
        let here = Place::Exterior(0xA001);
        set_peer(&mut app, Some(PlayerState::at(here, [1.0, 2.0, 3.0], 0.0)));
        assert!(guest_at(app.world().resource::<Coop>(), 1).is_some());
        set_peer(&mut app, Some(PlayerState { more: net::more_flag::LOADING, ..PlayerState::at(here, [1.0, 2.0, 3.0], 0.0) }));
        assert!(guest_at(app.world().resource::<Coop>(), 1).is_none(), "its world actions are refused");
        let mut p = Peer::default();
        note_loading(&mut p, true, 10.0);
        note_loading(&mut p, true, 10.0 + LOADING_CAP);
        assert!(!p.lost, "not yet past the cap");
        note_loading(&mut p, true, 10.0 + LOADING_CAP + 1.0);
        assert!(p.lost && p.loading_capped, "past the cap");
        note_loading(&mut p, false, 200.0);
        assert!(!p.lost && !p.loading_capped && p.loading_since.is_none(), "back with its first normal state");
        // A loss the link reported stays.
        p.lost = true;
        note_loading(&mut p, false, 201.0);
        assert!(p.lost);
    }

    #[test]
    fn a_state_is_logged_with_its_place_and_rounded_feet() {
        let s = PlayerState::at(Place::Exterior(0x1234), [-68375.4, 4800.6, 8700.0], std::f32::consts::FRAC_PI_2);
        assert_eq!(state_line(1, &s), "player 2 at worldspace 00001234 feet (-68375, 4801, 8700) yaw 90");
    }

    /// The host's wait or sleep is time passed for a guest; drift, a clock
    /// set back and the first clock of a join are not.
    #[test]
    fn the_hosts_hours_pass_for_a_guest_but_not_a_join() {
        assert_eq!(guest_hours_passed(1.0, true), Some(1.0), "an hour waited");
        assert_eq!(guest_hours_passed(8.0, true), Some(8.0), "a night slept");
        assert_eq!(guest_hours_passed(0.06, true), None, "drift");
        assert_eq!(guest_hours_passed(-3.0, true), None, "the guest's own wait pulled back");
        assert_eq!(guest_hours_passed(40.0, false), None, "a join: the guest's save's own time");
        assert_eq!(guest_hours_passed(500.0, true), Some(CLOCK_JUMP_MAX));
    }

    /// A joining guest's own quests are held from the host's welcome until it is
    /// flagged a guest (a DLC's start quest moved it on that first frame);
    /// a plain game, or one already a guest (the flag's own hold), or one whose link is
    /// gone, holds nothing here.
    #[test]
    fn a_joining_guest_runs_no_world_logic_before_the_guest_flag() {
        use super::holds_joining_world;
        assert!(holds_joining_world(true, false, true), "welcomed, not yet flagged a guest");
        assert!(!holds_joining_world(false, false, true), "not welcomed yet");
        assert!(!holds_joining_world(true, true, true), "flagged a guest once: follow_npcs holds it");
        assert!(!holds_joining_world(true, false, false), "the link is gone or a host's");
    }

    /// A host sends an actor it draws but is still putting on its cross at
    /// once as on it, not as off; one getting off is sent as off at once, as before.
    #[test]
    fn a_host_sends_one_being_put_on_as_on() {
        let cross = 0x0013_75D8;
        assert_eq!(sent_furniture(None, Some(cross)), (cross, true));
        assert_eq!(sent_furniture(None, None), (0, false));
        assert_eq!(sent_furniture(Some((cross, true, false)), None), (cross, true));
        assert_eq!(sent_furniture(Some((cross, false, false)), None), (cross, false));
        assert_eq!(sent_furniture(Some((cross, true, true)), Some(cross)), (0, false));
    }

    /// A new host's first states with no furniture leave a guest's actor on
    /// the furniture it is on here; once that hold is over, or with the host's furniture,
    /// the host's word goes.
    #[test]
    fn a_new_hosts_first_states_keep_a_guest_on_its_furniture() {
        let cross = 0x0013_75D8;
        assert_eq!(furniture_here(None, true, Some(cross)), Some((cross, true)));
        assert_eq!(furniture_here(None, false, Some(cross)), None);
        assert_eq!(furniture_here(None, true, None), None);
        assert_eq!(furniture_here(Some((0x0010_6192, false)), true, Some(cross)), Some((0x0010_6192, false)));
    }

    fn speech(speaker: u32, target: Option<u32>, remaining: f64) -> fnv_game::game::Speech {
        let mut s = lines_in(&[net::LineView { speaker, target: 0, topic: 0x10, info: 0x11, remaining: 1.0, flags: 0, conversation: 0 }], 0.0, None).remove(0);
        s.target = target.map(FormId);
        s.remaining = remaining;
        s.remote = false;
        s
    }

    /// A guest's game with no plugins, for the knock-downs' tests.
    fn bare_game() -> fnv_game::Game<'static> {
        let empty = crate::outfits::tests::empty_world_data();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let functions = fnv_script::FunctionTable::load(&path).unwrap();
        let no_refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        let no_forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let data: &'static fnv_game::GameData = Box::leak(Box::new(fnv_game::GameData::build(empty.lo, empty.schema, functions, &json, no_refs)));
        fnv_extender::new_game(data, fnv_sim::World::new(no_forms, no_refs, Default::default()), Default::default())
    }

    /// The host's ED-E (`NVDLC04EDEREF`, 0x04004D16) as the guest hears it.
    const EDE: u32 = 0x0400_4D16;

    fn ede_state(feet: [f32; 3], flags: u8) -> net::NpcState {
        net::NpcState { reference: EDE, feet, heading: 0.0, pitch: 0.0, flags, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 }
    }

    fn guest_step(track: &NpcTrack, t: f32) -> (RemotePose, f32) {
        let (before, ..) = track.pose(t - 0.05, 400.0).unwrap();
        let (feet, heading, moving) = track.pose(t, 400.0).unwrap();
        let distance = (feet[0] - before[0]).hypot(feet[1] - before[1]);
        (RemotePose { feet, heading, moving, furniture: None, space: 7, in_air: false }, distance)
    }

    #[test]
    fn guest_npc_walks_into_a_stop_even_when_the_new_pose_says_idle() {
        let mut track = NpcTrack::default();
        track.heard(0.0, ede_state([0.0; 3], npc_flag::MOVING));
        track.heard(0.1, ede_state([3.0, 0.0, 0.0], 0));
        let (pose, distance) = guest_step(&track, 0.075);
        assert!(!pose.moving);
        assert!(pose.walks(distance, 0.05));
        assert!(!pose.walks(0.0, 0.05));
    }

    #[test]
    fn guest_npc_follows_again_after_leaving_view_without_walking_the_placement() {
        let mut track = NpcTrack::default();
        track.heard(0.0, ede_state([0.0; 3], npc_flag::MOVING));
        track.samples.clear();
        track.heard(5.0, ede_state([600.0, 0.0, 0.0], 0));
        let (first, _) = guest_step(&track, 5.0);
        assert!(!first.walks(600.0, 0.05));
        track.heard(5.1, ede_state([606.0, 0.0, 0.0], 0));
        let (next, distance) = guest_step(&track, 5.075);
        assert!(next.walks(distance, 0.05));
    }

    #[test]
    fn guest_npc_runs_on_through_a_long_frame() {
        let pose = RemotePose { feet: [0.0; 3], heading: 0.0, moving: true, furniture: None, space: 7, in_air: false };
        assert!(pose.walks(955.0 * 0.2, 0.2));
        assert!(!pose.walks(600.0, 0.2));
        assert!(!RemotePose { moving: false, ..pose }.walks(955.0 * 0.2, 0.2));
    }

    #[test]
    fn guest_npc_small_corrections_stay_idle_even_with_the_moving_flag() {
        for speed in [5.0, 10.0] {
            let mut track = NpcTrack::default();
            track.heard(0.0, ede_state([0.0; 3], npc_flag::MOVING));
            track.heard(0.1, ede_state([speed * 0.1, 0.0, 0.0], npc_flag::MOVING));
            let (pose, distance) = guest_step(&track, 0.075);
            assert!(pose.moving);
            assert!(!pose.walks(distance, 0.05));
        }
    }

    fn lying(g: &fnv_game::Game, r: u32) -> bool {
        g.knockout(FormId(r)).is_some_and(|k| k.lying())
    }

    /// #6094: a guest's shot knocks the host's ED-E down on the host, so it lies on the
    /// guest's screen too; once the host's ED-E is up again, the guest's gets up, also
    /// when the guest no longer remembers having knocked it down (the host's states
    /// paused past [`NPC_FORGET`] meanwhile). Before, it lay for good there, following
    /// the host along the ground and looping its knock-down clip [observed: report
    /// R-QDRWBUFL's log].
    #[test]
    fn a_host_npc_knocked_down_by_a_guests_hit_gets_up_with_the_hosts() {
        let mut g = bare_game();
        let at = [5954.0, 6523.0, 13980.0];
        let mut npcs = HashMap::new();
        let mut t = NpcTrack::default();
        t.heard(0.0, ede_state(at, 0));
        npcs.insert(EDE, t);
        // Hovering, up on the host: nothing to do here.
        assert!(follow_knockdowns(&mut g, &npcs).is_empty());
        assert!(!lying(&g, EDE));
        // The host's ED-E goes down from the guest's hit: down here, held down.
        npcs.get_mut(&EDE).unwrap().heard(0.1, ede_state(at, npc_flag::KNOCKED));
        assert_eq!(follow_knockdowns(&mut g, &npcs), vec![(FormId(EDE), true)]);
        assert!(lying(&g, EDE) && g.extra.get(&FormId(EDE)).is_some_and(|e| e.unconscious), "down and held down here");
        // Still down on the host: no change, and this game's own clock does not get it up.
        npcs.get_mut(&EDE).unwrap().heard(0.2, ede_state(at, npc_flag::KNOCKED));
        assert!(follow_knockdowns(&mut g, &npcs).is_empty());
        g.time += 60.0;
        let _ = g.tick_knockouts(1.0);
        assert!(lying(&g, EDE), "held down while the host's lies");
        // The host's states pause (ED-E forgotten here), and come back with it up.
        npcs.clear();
        assert!(follow_knockdowns(&mut g, &npcs).is_empty());
        let mut t = NpcTrack::default();
        t.heard(5.0, ede_state(at, 0));
        npcs.insert(EDE, t);
        assert_eq!(follow_knockdowns(&mut g, &npcs), vec![(FormId(EDE), false)]);
        let k = g.knockout(FormId(EDE)).expect("getting up");
        assert!(k.rising.is_some() && !g.extra.get(&FormId(EDE)).is_some_and(|e| e.unconscious), "it gets up");
        // Its get-up clip over (`knockouts.rs`), the knock-down is over.
        g.finish_getting_up(FormId(EDE));
        assert!(g.knockout(FormId(EDE)).is_none() && !g.extra.get(&FormId(EDE)).is_some_and(|e| e.out_cold()));
        // And nothing more happens while the host's stays up.
        assert!(follow_knockdowns(&mut g, &npcs).is_empty());
    }

    /// Lying here however it came to (a knock-down this game started itself, with no
    /// state of the host's saying so): up on the host, it gets up here [design: a guest's
    /// copy of the host's NPC follows the host's knock-down, #6094]. A dead one is left
    /// to the deaths.
    #[test]
    fn a_host_npc_lying_only_on_the_guest_gets_up() {
        let mut g = bare_game();
        let e = g.extra.entry(FormId(EDE)).or_default();
        e.knocked_out = Some(fnv_game::unconscious::KnockOut { cause: fnv_game::unconscious::Cause::KnockedDown, at: 0.0, facing_up: Some(true), left_up: None, held: false, rising: None, pushed: false, shove: None });
        let mut npcs = HashMap::new();
        let mut t = NpcTrack::default();
        t.heard(0.0, ede_state([0.0, 0.0, 100.0], 0));
        npcs.insert(EDE, t);
        assert_eq!(follow_knockdowns(&mut g, &npcs), vec![(FormId(EDE), false)]);
        assert!(!lying(&g, EDE));
        // Dead on the host: not stood up here.
        let mut g = bare_game();
        let e = g.extra.entry(FormId(EDE)).or_default();
        e.knocked_out = Some(fnv_game::unconscious::KnockOut { cause: fnv_game::unconscious::Cause::KnockedDown, at: 0.0, facing_up: None, left_up: None, held: false, rising: None, pushed: false, shove: None });
        let mut t = NpcTrack::default();
        t.heard(0.0, ede_state([0.0, 0.0, 100.0], npc_flag::DEAD));
        npcs.insert(EDE, t);
        assert!(follow_knockdowns(&mut g, &npcs).is_empty());
        assert!(lying(&g, EDE));
    }

    /// A hovering robot's height reaches the guest as the host draws it: the host sends
    /// its drawn root, hover and all, and the guest draws it there, blended between two
    /// states and carried on past the last while it moves, never brought down to the
    /// ground (#6094: the host's ED-E was seen half sunk into the ground on a guest; its
    /// height in the states was not what sank it, its knock-down there was) [design].
    #[test]
    fn a_hovering_npcs_height_reaches_the_guest_as_the_host_draws_it() {
        // Bobbing over ground at z 13916, moving along x at 200 units/s.
        let hover = |k: u32| 13980.0 + if k.is_multiple_of(2) { 0.0 } else { 6.0 };
        let mut t = NpcTrack::default();
        for k in 0..4 {
            t.heard(k as f32 * 0.1, ede_state([5954.0 + k as f32 * 20.0, 6523.0, hover(k)], npc_flag::MOVING));
        }
        let top = 400.0;
        let mut at = 0.0;
        while at < 0.3 {
            let (feet, _, _) = t.pose(at, top).unwrap();
            assert!((13980.0..=13986.0).contains(&feet[2]), "drawn at z {} at {at}: not the host's height", feet[2]);
            at += 1.0 / 60.0;
        }
        // Halfway between two states: halfway between their heights.
        let (mid, _, _) = t.pose(0.05, top).unwrap();
        assert!((mid[2] - 13983.0).abs() < 1e-3, "{mid:?}");
        // Past the last state, carried on along its way at the height it was going.
        let (on, _, moving) = t.pose(0.35, top).unwrap();
        assert!(moving && on[2] > 13916.0 + 50.0, "carried on at z {}", on[2]);
        // Standing (not moving): at the last state's height exactly.
        let mut still = NpcTrack::default();
        still.heard(0.0, ede_state([0.0, 0.0, 13980.0], 0));
        assert_eq!(still.pose(1.0, top).unwrap().0[2], 13980.0);
    }

    /// Two of an NPC's states heard in one frame (one came late) are blended over time,
    /// not put on at once: a runner at about 516 units/s snapped 48-56
    /// units on a guest [observed: buckallobill, in game, FNV 1.4.0.525].
    #[test]
    fn npc_states_heard_in_one_frame_are_blended_not_snapped() {
        let state = |x: f32| net::NpcState { reference: 0x0013_49B6, feet: [x, 0.0, 0.0], heading: 0.0, pitch: 0.0, flags: 0, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 };
        let mut t = NpcTrack::default();
        t.heard(0.0, state(0.0));
        // The next round's state is late: it comes with the one after, in one frame.
        t.heard(0.2, state(52.0));
        t.heard(0.2, state(104.0));
        assert!(t.samples[2].0 > t.samples[1].0, "spaced: {:?}", t.samples.iter().map(|s| s.0).collect::<Vec<_>>());
        // Drawn frame by frame (60 fps) across them, no frame's step is longer than the run's.
        let mut last = t.pose(0.0, 516.0 * NPC_RUN_ROOM).unwrap().0[0];
        let mut at = 0.0;
        while at < 0.4 {
            at += 1.0 / 60.0;
            let x = t.pose(at, 516.0 * NPC_RUN_ROOM).unwrap().0[0];
            assert!(x - last < 48.0, "put {} units on at {at}", x - last);
            last = x;
        }
        assert_eq!(last, 104.0);
        // States on time keep the times they came at.
        let mut ok = NpcTrack::default();
        for k in 0..4 {
            ok.heard(k as f32 * 0.1, state(k as f32 * 52.0));
        }
        assert!(ok.samples.iter().enumerate().all(|(k, s)| (s.0 - k as f32 * 0.1).abs() < 1e-6));
    }

    /// An NPC running about 430 units/s far from the guest, its poses sent at 3 Hz
    /// (every 6 or 7 ticks of 0.05 s): drawn frame by frame, it runs on every frame and
    /// is never held still and put 131-166 units on [observed: buckallobill, in game, FNV 1.4.0.525].
    #[test]
    fn a_far_npc_sent_at_three_hz_runs_smoothly() {
        let state = |x: f32| net::NpcState { reference: 0x0100_B824, feet: [x, 0.0, 0.0], heading: 0.0, pitch: 0.0, flags: npc_flag::MOVING, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 };
        let run = 430.0;
        let top = run * NPC_RUN_ROOM;
        let mut t = NpcTrack::default();
        let (mut now, mut next_sent, mut ticks) = (0.0f32, 0.0f32, 0u32);
        let mut last: Option<f32> = None;
        while now < 6.0 {
            if now >= next_sent {
                // As `replication` pushes a pose: stamped when it came.
                t.samples.push_back((now, state(now * run)));
                while t.samples.len() > 8 {
                    t.samples.pop_front();
                }
                ticks += 1;
                next_sent += if ticks % 2 == 0 { 0.30 } else { 0.35 };
            }
            t.delay = eased_delay(t.delay, t.spacing(), 1.0 / 60.0);
            let x = t.pose(now - t.delay, top).unwrap().0[0];
            if let (Some(l), true) = (last, now > 1.5) {
                let step = x - l;
                assert!(step < 48.0, "put {step:.0} units on at {now:.2} s (delay {:.2})", t.delay);
                assert!(step > 0.0, "held still at {now:.2} s (delay {:.2})", t.delay);
            }
            last = Some(x);
            now += 1.0 / 60.0;
        }
        // Its delay settled at one and a half of its rounds.
        assert!((t.delay - 0.325 * NPC_DELAY_ROUNDS).abs() < 0.05, "delay {}", t.delay);
    }

    /// Running on as it goes far from the guest: its poses come at 10 Hz, then at 3 Hz.
    /// Drawn frame by frame, no frame puts it more than a few frames' run on, and it is
    /// not held still (22-65 unit steps every 0.35 s) [observed: buckallobill, in game, FNV 1.4.0.525].
    #[test]
    fn an_npc_whose_poses_slow_down_runs_on_smoothly() {
        let state = |x: f32| net::NpcState { reference: 0x0100_B824, feet: [x, 0.0, 0.0], heading: 0.0, pitch: 0.0, flags: npc_flag::MOVING, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 };
        let run = 430.0;
        let mut t = NpcTrack::default();
        let (mut now, mut next_sent) = (0.0f32, 0.0f32);
        let mut last: Option<f32> = None;
        let mut biggest = 0.0f32;
        while now < 8.0 {
            if now >= next_sent {
                t.samples.push_back((now, state(now * run)));
                while t.samples.len() > 8 {
                    t.samples.pop_front();
                }
                next_sent += if now < 3.0 { 0.1 } else { 0.35 };
            }
            t.delay = eased_delay(t.delay, t.spacing(), 1.0 / 60.0);
            let x = t.pose(now - t.delay, run * NPC_RUN_ROOM).unwrap().0[0];
            if let (Some(l), true) = (last, now > 0.5) {
                biggest = biggest.max((x - l).abs());
                assert!(x - l > -1.0, "went back {:.0} units at {now:.2} s", l - x);
            }
            last = Some(x);
            now += 1.0 / 60.0;
        }
        // A frame's run is 7 units; a correction when a pose comes stays far under the
        // 48 units a frame that count as a placement.
        assert!(biggest < 24.0, "largest step {biggest:.0}");
    }

    /// An NPC in a fight, its poses coming at the top rate, is drawn 0.1 s behind (not
    /// 0.2 s or more), reached within a quarter second; one that is not stays at 0.2 s
    /// (#6393). Its states spaced as they come at 20 Hz do not drift later than they came.
    #[test]
    fn a_fighting_npc_is_drawn_two_rounds_of_the_top_rate_behind() {
        const { assert!((NPC_FIGHT_DELAY - 0.1).abs() < 1e-6) };
        assert_eq!(eased_npc_delay(0.0, 0.05, 1.0 / 60.0, true), NPC_FIGHT_DELAY);
        assert_eq!(eased_npc_delay(0.0, 0.05, 1.0 / 60.0, false), NPC_DELAY);
        // From a quiet NPC's 0.2 s: a quarter of the way in 1/16 s, all of it in a quarter second.
        let step = eased_npc_delay(NPC_DELAY, 0.05, NPC_FIGHT_EASE / 4.0, true);
        assert!(step < NPC_DELAY && step > NPC_FIGHT_DELAY, "{step}");
        assert!((eased_npc_delay(NPC_DELAY, 0.05, NPC_FIGHT_EASE, true) - NPC_FIGHT_DELAY).abs() < 1e-6);
        // A fight whose states come slower still follows them (never in front of the newest).
        assert!((eased_npc_delay(0.0, 0.2, 1.0 / 60.0, true) - 0.2 * NPC_DELAY_ROUNDS).abs() < 1e-6);
        // 20 Hz states heard on time keep the times they came at.
        let state = |x: f32| net::NpcState { reference: 1, feet: [x, 0.0, 0.0], heading: 0.0, pitch: 0.0, flags: npc_flag::AIMING, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 };
        let mut t = NpcTrack::default();
        for k in 0..8 {
            t.heard(k as f32 * 0.05, state(k as f32 * 26.0));
        }
        assert!(t.samples.iter().enumerate().all(|(k, s)| (s.0 - k as f32 * 0.05).abs() < 1e-6), "{:?}", t.samples.iter().map(|s| s.0).collect::<Vec<_>>());
        assert!(t.fighting(0.4), "aiming");
        // Drawn at its pace, 0.1 s behind: where it was 0.1 s ago, not 0.2 s.
        let x = t.pose(0.35 - NPC_FIGHT_DELAY, 5000.0).unwrap().0[0];
        assert!((x - 0.25 / 0.05 * 26.0).abs() < 1.0, "{x}");
        // Not aiming and no attack: not fighting; an attack makes it so for a moment.
        let mut q = NpcTrack::default();
        q.heard(0.0, net::NpcState { flags: 0, ..state(0.0) });
        assert!(!q.fighting(0.0));
        q.attacked_at = Some(1.0);
        assert!(q.fighting(1.0 + AIM_AFTER_ATTACK - 0.1) && !q.fighting(1.0 + AIM_AFTER_ATTACK + 0.1));
    }

    #[test]
    fn the_delay_eases_to_its_rounds_within_bounds() {
        // First drawn: at once.
        assert_eq!(eased_delay(0.0, 0.1, 1.0 / 60.0), NPC_DELAY);
        assert_eq!(eased_delay(0.0, 2.0, 1.0 / 60.0), NPC_DELAY_MAX);
        // From 10 Hz to 3 Hz: a sixtieth of the way in a frame, all of it in a second.
        let d = eased_delay(NPC_DELAY, 0.35, 1.0 / 60.0);
        assert!(d > NPC_DELAY && d < NPC_DELAY + 0.01, "{d}");
        assert!((eased_delay(NPC_DELAY, 0.35, NPC_DELAY_EASE) - 0.525).abs() < 1e-4);
        // The far actor's 3 Hz rounds are no gap.
        const { assert!(NPC_GAP > 0.35 * 1.5) };
    }

    /// A script's move of one of the host's NPCs is drawn as a jump at its time, not a
    /// slide; a walk is blended (a scripted move-to-marker slid on a guest at 1069
    /// units/s) [observed: buckallobill, in game, FNV 1.4.0.525].
    #[test]
    fn an_npc_moved_by_a_script_jumps_and_a_walking_one_is_blended() {
        let state = |x: f32, space: u32| net::NpcState { reference: 0x0012_FCD2, feet: [x, 0.0, 0.0], heading: 0.0, pitch: 0.0, flags: 0, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space };
        let track = |a: (f32, f32, u32), b: (f32, f32, u32)| NpcTrack { samples: [(a.0, state(a.1, a.2)), (b.0, state(b.1, b.2))].into(), ..NpcTrack::default() };
        // A walk: 30 units in a round, half way at half the time.
        let walk = track((0.0, 0.0, 7), (0.1, 30.0, 7));
        assert!((walk.pose(0.05, NPC_JUMP_SPEED).unwrap().0[0] - 15.0).abs() < 0.01);
        // A move of 1000 units in a round: where it was, then where it went.
        let moved = track((0.0, 0.0, 7), (0.1, 1000.0, 7));
        assert_eq!(moved.pose(0.05, NPC_JUMP_SPEED).unwrap().0[0], 0.0);
        // Not sent for a while (faded out) and 1000 units on: no slide either.
        let faded = track((0.0, 0.0, 7), (2.0, 1000.0, 7));
        assert_eq!(faded.pose(1.0, NPC_JUMP_SPEED).unwrap().0[0], 0.0);
        // 140 units in a round (1400 units/s) by one that runs 450: a jump; by one
        // that runs 955 (a cazador): its run, blended.
        let enabled = track((0.0, 0.0, 7), (0.1, 140.0, 7));
        assert_eq!(enabled.pose(0.05, 450.0 * NPC_RUN_ROOM).unwrap().0[0], 0.0);
        assert!((enabled.pose(0.05, 955.0 * NPC_RUN_ROOM).unwrap().0[0] - 70.0).abs() < 0.01);
        // Into another space: no blend across.
        let door = track((0.0, 0.0, 7), (0.1, 10.0, 8));
        assert_eq!(door.pose(0.05, NPC_JUMP_SPEED).unwrap().0[0], 0.0);
    }

    /// The host's lines reach a guest as the host says them: its player is the host's
    /// puppet there, a guest's actor that guest's player (or its puppet on another
    /// guest); a line by an actor the host's scripts made is not sent; the time left
    /// counts down from when they came.
    #[test]
    fn the_hosts_lines_reach_a_guest_with_its_people() {
        let stand_in = FormId(0xFF00_0812);
        let mut scene = speech(0x0010_4C3A, Some(0x0010_4C1D), 4.0);
        scene.conversation = Some(3);
        scene.say_to = true;
        let hello = speech(0x0010_4C3A, Some(FormId::PLAYER_REF.0), 2.0);
        let to_guest = speech(0x0010_4C1D, Some(stand_in.0), 1.0);
        let made = speech(0xFF00_0900, None, 5.0);
        let mut own_remote = speech(0x0010_4C1D, None, 5.0);
        own_remote.remote = true;
        let out = lines_out(&[scene.clone(), hello, to_guest, made, own_remote], |r| (r == stand_in).then_some(1));
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!((out[1].target, out[2].target), (net::LineView::HOST, net::LineView::guest(1)));
        // On guest 1, half a second later.
        let heard = lines_in(&out, 0.5, Some(1));
        assert_eq!(heard.len(), 3);
        assert!(heard.iter().all(|s| s.remote));
        assert_eq!((heard[0].speaker, heard[0].target, heard[0].conversation, heard[0].say_to), (scene.speaker, scene.target, Some(3), true));
        assert!((heard[0].remaining - 3.5).abs() < 1e-6);
        assert_eq!(heard[1].target, Some(FormId(PUPPET_REF)));
        assert_eq!(heard[2].target, Some(FormId::PLAYER_REF));
        // On guest 2, the line to guest 1 turns to guest 1's puppet; past its end, gone.
        let other = lines_in(&out, 0.5, Some(2));
        assert_eq!(other[2].target, Some(FormId(PUPPET_REF + 1)));
        assert_eq!(lines_in(&out, 1.5, Some(2)).len(), 2);
        assert!(lines_in(&out, 4.5, Some(2)).is_empty());
        // A player's voice goes by the voice table, not here: the host's own lines and its
        // stand-in for a guest are not sent as speakers.
        let host_grunt = speech(FormId::PLAYER_REF.0, None, 1.0);
        let stand_in_line = speech(stand_in.0, None, 1.0);
        assert!(lines_out(&[host_grunt, stand_in_line], |r| (r == stand_in).then_some(1)).is_empty());
    }

    /// A line the host holds at its end (Click to Continue Dialogue: its player has not
    /// clicked) is heard once by a guest, not begun again at each of the host's updates
    /// (#9599); it ends when the host says so, or when the host is not heard. A guest who
    /// comes to it then does not begin it.
    #[test]
    fn a_line_the_host_holds_at_its_end_is_heard_once() {
        let mut held = speech(0x0010_4C3A, Some(FormId::PLAYER_REF.0), 1e-6);
        let mut g = bare_game();
        // How often the line is begun over `seconds` of updates 0.25 s apart, 60 frames a
        // second, the first update with `first` seconds left.
        let begun = |g: &mut fnv_game::Game, held: &mut fnv_game::game::Speech, first: f64| {
            let (mut times, mut said) = (0, false);
            for frame in 0..120 {
                let (update, ago) = (frame / 15, (frame % 15) as f32 / 60.0);
                held.remaining = (first - update as f64 * 0.25).max(1e-6);
                g.set_remote_speech(lines_in(&lines_out(std::slice::from_ref(held), |_| None), ago, Some(1)), |_| false);
                let now = g.speech.iter().any(|s| s.remote);
                times += usize::from(now && !said);
                said = now;
            }
            (times, said)
        };
        assert_eq!(begun(&mut g, &mut held, 0.6), (1, true));
        // The host's player clicked: over at once.
        g.set_remote_speech(lines_in(&[], 0.0, Some(1)), |_| false);
        assert!(g.speech.is_empty());
        assert_eq!(begun(&mut g, &mut held, 0.0), (0, false), "first heard at its end");
        // The host not heard any more: a line does not stay up for good.
        assert!(lines_in(&lines_out(&[held], |_| None), LINE_LINGER, Some(1)).is_empty());
    }

    fn placed(id: u32, disabled: bool) -> fnv_sim::refs::PlacedRef {
        fnv_sim::refs::PlacedRef {
            id: FormId(id), sig: *b"REFR", edid: None, base: FormId(0x1F), cell: None, stored_in: None, plugin: 0,
            flags: if disabled { fnv_sim::refs::FLAG_INITIALLY_DISABLED } else { 0 },
            in_persistent_group: false, pos: [0.0; 3], rot: [0.0; 3], scale: None, count: None, ammo: None,
            health: None, owner: None, lock: None, teleport: None, enable_parent: None, linked: None,
            patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
            open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
        }
    }

    /// A placed actor is any ACHR or ACRE, whatever its base: an NPC_ or CREA, or a leveled
    /// LVLN or LVLC (most generic NPCs, nearly all creatures). A crate, or a reference the
    /// plugins do not hold, is not one.
    #[test]
    fn the_hosts_placed_actors_include_leveled_ones() {
        let mut table = fnv_sim::RefTable::default();
        for (id, sig, base) in [
            (0x0010_0001, *b"ACHR", 0x0010_00A1), // an NPC_ base
            (0x0010_0002, *b"ACHR", 0x0010_00A2), // an LVLN base
            (0x0010_0003, *b"ACRE", 0x0010_00A3), // an LVLC base
            (0x0010_0004, *b"REFR", 0x0010_00A4), // a crate
        ] {
            let mut p = placed(id, false);
            p.sig = sig;
            p.base = FormId(base);
            table.refs.insert(p.id, p);
        }
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(table));
        let check = HostForms { forms, refs };
        assert!(check.actor(0x0010_0001) && check.actor(0x0010_0002) && check.actor(0x0010_0003));
        assert!(!check.actor(0x0010_0004), "a crate");
        assert!(!check.actor(0xFF00_0001), "made at run time");
    }

    /// The host's world's presence reaches a guest's (module notes): the host's own flags
    /// that differ from the plugins' (Sunny's bottles, enabled by their disabled parent
    /// marker; a crate it disabled) are taken; once the whole list is in, what only the
    /// guest's game changed (its own done quest's sign) takes the plugins' flag again,
    /// except what is skipped (the NPCs the host draws); leaving puts it all back.
    #[test]
    fn the_hosts_world_presence_wins_on_a_guest() {
        const BOTTLE: u32 = 0x0010_A202;
        const PARENT: u32 = 0x0016_8A92;
        const CRATE: u32 = 0x0010_0001;
        const SIGN: u32 = 0x0010_0002;
        const GECKO: u32 = 0x0010_0003;
        let mut table = fnv_sim::RefTable::default();
        let mut bottle = placed(BOTTLE, false);
        bottle.enable_parent = Some(fnv_sim::refs::EnableParent { reference: FormId(PARENT), opposite: false, pop_in: false });
        for p in [bottle, placed(PARENT, true), placed(CRATE, false), placed(SIGN, true), placed(GECKO, true)] {
            table.refs.insert(p.id, p);
        }
        // Leaked: `enable_children` keeps the first table it reads by its address.
        let table: &'static fnv_sim::RefTable = Box::leak(Box::new(table));
        let forms = fnv_sim::FormStore::default();
        let mut host = fnv_sim::World::new(&forms, table, Default::default());
        host.set_enabled(FormId(PARENT), true).unwrap();
        host.set_enabled(FormId(CRATE), false).unwrap();
        let _ = host.get(FormId(BOTTLE)).unwrap();
        let list = presence_of(&host, Flag::Enabled);
        assert_eq!(list, vec![(CRATE, false), (PARENT, true)]);

        let mut guest = fnv_sim::World::new(&forms, table, Default::default());
        guest.set_enabled(FormId(SIGN), true).unwrap();
        guest.set_enabled(FormId(GECKO), true).unwrap();
        assert!(!guest.is_enabled(FormId(BOTTLE)).unwrap());
        let mut heard = HostPresence::default();
        heard.hear(1, 0, 1, list);
        let skip = |r: FormId| r == FormId(GECKO);
        let mut was = HashMap::new();
        let flipped = follow_presence(&mut guest, Flag::Enabled, &std::mem::take(&mut heard.fresh), &skip, &mut was);
        assert_eq!(flipped.len(), 2);
        assert!(guest.is_enabled(FormId(BOTTLE)).unwrap(), "the bottles come with their parent");
        // Their collision is asked for too [observed: buckallobill, in game: a guest's shots went through bottles drawn with no body].
        let mut told = with_enable_children(table, flipped);
        told.sort();
        assert_eq!(told, vec![FormId(CRATE), FormId(BOTTLE), FormId(PARENT)]);
        assert!(!guest.is_enabled(FormId(CRATE)).unwrap());
        assert_eq!(undo_own_presence(&mut guest, Flag::Enabled, &heard.whole.take().unwrap(), &skip, &mut was).len(), 1);
        assert!(!guest.is_enabled(FormId(SIGN)).unwrap());
        assert!(guest.is_enabled(FormId(GECKO)).unwrap(), "skipped");
        // Leaving co-op: as it was.
        for (r, on) in was.drain() {
            guest.set_enabled(r, on).unwrap();
        }
        assert!(guest.is_enabled(FormId(SIGN)).unwrap() && guest.is_enabled(FormId(CRATE)).unwrap() && !guest.is_enabled(FormId(BOTTLE)).unwrap());
    }

    /// #6095: a downed player 2 vanished from player 1's half (its stand-in was disabled,
    /// which hid its body) and stayed so after a revive.
    #[test]
    fn a_downed_players_stand_in_stays_in_the_world_but_is_not_hit() {
        assert_eq!(stand_in_presence(true, false, false, false), (true, true), "up and here: in the world, hit");
        assert_eq!(stand_in_presence(true, false, true, false), (true, false), "down: still drawn, never hit");
        assert_eq!(stand_in_presence(true, true, false, false), (false, false), "out of touch: out of the world");
        assert_eq!(stand_in_presence(false, false, true, false), (false, false), "elsewhere: out of this world");
        assert_eq!(stand_in_presence(true, false, false, true), (false, false), "loading: out of the world at once");
        assert_eq!(stand_in_presence(true, false, true, true), (false, false), "down and loading: out of the world");
    }

    /// [observed: buckallobill, in game, FNV 1.4.0.525] A guest whose own game finished Ghost Town
    /// Gunfight (the Powder Gangers killed, and disabled as the plugin places them) joins
    /// a host mid-quest. The ganger the host has alive and drawn here is up again and
    /// enabled on the guest; one dead on the host is left to the deaths (dead here too);
    /// one the host disabled is not brought back.
    #[test]
    fn a_guests_own_dead_gangers_are_alive_as_in_the_hosts_world() {
        const CELL: u32 = 0x0010_C000;
        const ALIVE: u32 = 0x0010_4C70;
        const KILLED: u32 = 0x0010_4C72;
        const GONE: u32 = 0x0010_4C73;
        const UNPLACED: u32 = 0x0010_4C75;
        let mut table = fnv_sim::RefTable::default();
        for (id, disabled) in [(FormId::PLAYER_REF.0, false), (ALIVE, true), (KILLED, true), (GONE, true), (UNPLACED, true)] {
            let mut p = placed(id, disabled);
            p.cell = Some(FormId(CELL));
            table.refs.insert(p.id, p);
        }
        let forms = fnv_sim::FormStore::default();
        let mut world = fnv_sim::World::new(&forms, &table, Default::default());
        let _ = world.get(FormId::PLAYER_REF).unwrap();
        let empty = crate::outfits::tests::empty_world_data();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let functions = fnv_script::FunctionTable::load(&path).unwrap();
        let no_refs: &'static fnv_sim::RefTable = Box::leak(Box::default());
        let no_forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let data: &'static fnv_game::GameData = Box::leak(Box::new(fnv_game::GameData::build(empty.lo, empty.schema, functions, &json, no_refs)));
        let mut g = fnv_extender::new_game(data, fnv_sim::World::new(no_forms, no_refs, Default::default()), Default::default());
        // The guest's own game: every ganger killed.
        for r in [ALIVE, KILLED, GONE, UNPLACED] {
            g.extra.entry(FormId(r)).or_default().dead = true;
        }
        let sample = |r: u32, flags: u8| net::NpcState { reference: r, feet: [10.0, 20.0, 30.0], heading: 0.0, pitch: 0.0, flags, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: true, space: 0 };
        let mut npcs = HashMap::new();
        for (r, flags) in [(ALIVE, 0), (KILLED, npc_flag::DEAD), (GONE, 0)] {
            let mut t = NpcTrack::default();
            t.samples.push_back((10.0, sample(r, flags)));
            npcs.insert(r, t);
        }
        // One the host drew this frame, its body not put where it stands yet: at the origin.
        let mut t = NpcTrack::default();
        t.samples.push_back((10.0, net::NpcState { feet: [0.0; 3], ..sample(UNPLACED, 0) }));
        npcs.insert(UNPLACED, t);
        let host_disabled = HashSet::from([GONE]);
        let enabled = place_like_host(&mut world, &mut g, &npcs, &host_disabled, 5.0, 10.2);
        assert_eq!(enabled, vec![FormId(ALIVE)]);
        assert!(world.is_enabled(FormId(ALIVE)).unwrap() && !g.is_dead(FormId(ALIVE)), "alive and drawn as in the host's world");
        assert!(!world.is_enabled(FormId(KILLED)).unwrap() && g.is_dead(FormId(KILLED)), "dead on the host: left to the deaths");
        assert!(!world.is_enabled(FormId(GONE)).unwrap(), "the host disabled it");
        assert!(!world.is_enabled(FormId(UNPLACED)).unwrap() && g.is_dead(FormId(UNPLACED)), "a sample at the origin is no place: left for the next");
        // Revived where the host has it, not where the corpse (or nothing) put it here.
        assert_eq!(world.peek(FormId(ALIVE)).map(|s| s.pos), Some([10.0, 20.0, 30.0]), "stands up at the host's feet");
    }

    fn test_game_data(table: &fnv_sim::RefTable) -> fnv_game::GameData {
        let empty = crate::outfits::tests::empty_world_data();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        let json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let functions = fnv_script::FunctionTable::load(&path).unwrap();
        fnv_game::GameData::build(empty.lo, empty.schema, functions, &json, table)
    }

    /// A creature killed on the host gets its death item in the real simulation world,
    /// not `rt.game`'s stand-in world (which has no state for the body and would record
    /// the drop as owed there while leaving the real body empty for the guest).
    #[test]
    fn a_dead_creature_from_the_host_gets_its_death_item_in_the_real_world() {
        const CELL: u32 = 0x0010_C000;
        const MEAT: u32 = 0x0010_0881;
        const DROPS: u32 = 0x0010_0890;
        const CREA: u32 = 0x0010_0840;
        const BEAST: u32 = 0x0010_0320;
        let mut table = fnv_sim::RefTable::default();
        let mut beast = placed(BEAST, false);
        beast.sig = *b"ACRE";
        beast.base = FormId(CREA);
        beast.cell = Some(FormId(CELL));
        table.refs.insert(beast.id, beast);
        let mut forms = fnv_sim::FormStore::default();
        forms.sigs.insert(FormId(CREA), *b"CREA");
        forms.bases.insert(FormId(CREA), fnv_sim::forms::BaseForm {
            id: FormId(CREA),
            sig: *b"CREA",
            edid: None,
            name: None,
            script: None,
            prompt: None,
            voice_filter: false,
            data: fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None }),
        });
        forms.sigs.insert(FormId(DROPS), *b"LVLI");
        forms.bases.insert(FormId(DROPS), fnv_sim::forms::BaseForm {
            id: FormId(DROPS),
            sig: *b"LVLI",
            edid: None,
            name: None,
            script: None,
            prompt: None,
            voice_filter: false,
            data: fnv_sim::forms::BaseData::LeveledItem(fnv_sim::forms::LeveledList {
                chance_none: 0,
                all_levels: false,
                each: false,
                use_all: false,
                global: None,
                entries: vec![fnv_sim::forms::LeveledEntry { level: 1, item: FormId(MEAT), count: 1, condition: None }],
            }),
        });
        let mut data = test_game_data(&table);
        data.actors.insert(FormId(CREA), fnv_game::data::ActorDef { sig: *b"CREA", death_item: Some(FormId(DROPS)), ..Default::default() });
        let mut world = fnv_sim::World::new(&forms, &table, Default::default());
        // The real world has state for the live creature; the stand-in world does not.
        assert_eq!(world.item_count(FormId(BEAST), FormId(MEAT)).unwrap(), 0);
        let stand_in = fnv_sim::World::new(&forms, &table, Default::default());
        let mut g = fnv_extender::new_game(&data, stand_in, Default::default());
        let mut npcs = HashMap::new();
        let mut t = NpcTrack::default();
        t.samples.push_back((10.0, net::NpcState { reference: BEAST, feet: [10.0, 20.0, 30.0], heading: 0.0, pitch: 0.0, flags: npc_flag::DEAD, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 0 }));
        npcs.insert(BEAST, t);

        let died = follow_deaths(&mut g, Some(&mut world), &npcs);
        assert_eq!(died, vec![BEAST]);
        assert!(g.is_dead(FormId(BEAST)));
        assert_eq!(world.item_count(FormId(BEAST), FormId(MEAT)).unwrap(), 1, "death item rolled into the real body");
        assert!(g.world.owed_death_items().is_empty(), "nothing owed on the stand-in world");
        assert_eq!(g.world.item_count(FormId(BEAST), FormId(MEAT)).unwrap(), 0, "stand-in stays untouched");
    }

    /// A dead actor revived to match the host restocks its carried items in the real
    /// simulation world, not `rt.game`'s stand-in world.
    #[test]
    fn a_revived_actor_from_the_host_restocks_in_the_real_world() {
        const CELL: u32 = 0x0010_C000;
        const ITEM: u32 = 0x0010_0882;
        const NPC: u32 = 0x0010_0841;
        const ALIVE: u32 = 0x0010_4C70;
        let mut table = fnv_sim::RefTable::default();
        let mut player = placed(FormId::PLAYER_REF.0, false);
        player.cell = Some(FormId(CELL));
        table.refs.insert(player.id, player);
        let mut actor = placed(ALIVE, false);
        actor.sig = *b"ACHR";
        actor.base = FormId(NPC);
        actor.cell = Some(FormId(CELL));
        table.refs.insert(actor.id, actor);
        let mut forms = fnv_sim::FormStore::default();
        forms.sigs.insert(FormId(NPC), *b"NPC_");
        forms.bases.insert(FormId(NPC), fnv_sim::forms::BaseForm {
            id: FormId(NPC),
            sig: *b"NPC_",
            edid: None,
            name: None,
            script: None,
            prompt: None,
            voice_filter: false,
            data: fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase {
                entries: vec![fnv_sim::forms::Entry::new(FormId(ITEM), 1)],
                attributes: None,
            }),
        });
        let data = test_game_data(&table);
        let mut world = fnv_sim::World::new(&forms, &table, Default::default());
        let _ = world.get(FormId::PLAYER_REF).unwrap();
        // Looted while dead in the real world; untouched in the stand-in.
        assert_eq!(world.remove_item(FormId(ALIVE), FormId(ITEM), 1).unwrap(), 1);
        assert_eq!(world.item_count(FormId(ALIVE), FormId(ITEM)).unwrap(), 0);
        let stand_in = fnv_sim::World::new(&forms, &table, Default::default());
        let mut g = fnv_extender::new_game(&data, stand_in, Default::default());
        g.extra.entry(FormId(ALIVE)).or_default().dead = true;
        let mut npcs = HashMap::new();
        let mut t = NpcTrack::default();
        t.samples.push_back((10.0, net::NpcState { reference: ALIVE, feet: [10.0, 20.0, 30.0], heading: 0.0, pitch: 0.0, flags: 0, weapon: 0, attacks: 0, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 0 }));
        npcs.insert(ALIVE, t);

        place_like_host(&mut world, &mut g, &npcs, &HashSet::new(), 5.0, 10.2);
        assert!(!g.is_dead(FormId(ALIVE)));
        assert_eq!(world.item_count(FormId(ALIVE), FormId(ITEM)).unwrap(), 1, "revive restocks the real body");
        assert!(g.world.peek(FormId(ALIVE)).is_none(), "stand-in stays untouched");
    }

    /// The host's doors reach a guest's: a door the host opened opens, one only the
    /// guest's game opened closes again, except the one its player just used; a load door
    /// takes no part.
    #[test]
    fn the_hosts_doors_win_on_a_guest() {
        const OPENED: u32 = 0x0010_0D01;
        const OWN: u32 = 0x0010_0D02;
        const USED: u32 = 0x0010_0D03;
        const LOAD: u32 = 0x0010_0D04;
        let mut table = fnv_sim::RefTable::default();
        let mut load = placed(LOAD, false);
        load.teleport = Some(fnv_sim::refs::Teleport { door: FormId(0x0010_0D05), pos: [0.0; 3], rot: [0.0; 3], no_alarm: false });
        for p in [placed(OPENED, false), placed(OWN, false), placed(USED, false), load] {
            table.refs.insert(p.id, p);
        }
        let forms = fnv_sim::FormStore::default();
        let mut host = fnv_sim::World::new(&forms, &table, Default::default());
        host.get(FormId(OPENED)).unwrap().open = true;
        host.get(FormId(LOAD)).unwrap().open = true;
        let list = presence_of(&host, Flag::Open);
        assert_eq!(list, vec![(OPENED, true)]);

        let mut guest = fnv_sim::World::new(&forms, &table, Default::default());
        guest.get(FormId(OWN)).unwrap().open = true;
        guest.get(FormId(USED)).unwrap().open = true;
        let mut heard = HostPresence::default();
        heard.hear(1, 0, 1, list);
        let skip = |r: FormId| r == FormId(USED);
        let mut was = HashMap::new();
        assert_eq!(follow_presence(&mut guest, Flag::Open, &std::mem::take(&mut heard.fresh), &skip, &mut was).len(), 1);
        assert_eq!(undo_own_presence(&mut guest, Flag::Open, &heard.whole.take().unwrap(), &skip, &mut was).len(), 1);
        let open = |r: u32| door_open(&guest, FormId(r)).unwrap();
        assert!(open(OPENED) && !open(OWN) && open(USED));
        assert_eq!(door_open(&guest, FormId(LOAD)), None, "a load door");
    }

    /// A guest has the host's whole list only once every page of one serial came; a new
    /// serial starts again.
    #[test]
    fn the_whole_presence_list_is_every_page_of_one_serial() {
        let mut p = HostPresence::default();
        p.hear(4, 0, 2, vec![(1, true)]);
        assert!(p.whole.is_none());
        p.hear(5, 1, 2, vec![(2, true)]);
        assert!(p.whole.is_none(), "another serial");
        p.hear(5, 0, 2, vec![(3, false)]);
        assert_eq!(p.whole.take(), Some(HashSet::from([2, 3])));
        assert_eq!(p.fresh.len(), 3);
    }

    /// A guest hides its own actors near the host that the host's world does not draw;
    /// not the host's NPCs, not those far off, not the other players' puppets.
    #[test]
    fn what_the_host_does_not_have_near_it_is_hidden() {
        let host = [1000.0, 1000.0, 50.0];
        let drawn = [
            (0x0010_4C3A, [1100.0, 900.0, 0.0]),
            (0x0010_4C1D, [1200.0, 1000.0, 0.0]),
            (0x0010_5000, [9000.0, 1000.0, 0.0]),
            (PUPPET_REF, [1000.0, 1000.0, 50.0]),
            (0xFF00_0123, [1000.0, 1500.0, 0.0]),
        ];
        let heard: HashSet<u32> = [0x0010_4C3A].into();
        let hidden = not_in_hosts_world(&drawn, &heard, host, HIDE_REACH);
        assert_eq!(hidden, [0x0010_4C1D, 0xFF00_0123].into());
    }

    #[test]
    fn a_guests_limb_damage_is_taken_only_up_to_the_cap() {
        let hit = |damage: f64, points: bool| RelayedHit { target: FormId(1), dealt: 20.0, weapon: None, location: 1, critical: false, power: false, limb: Some(fnv_game::combat::LimbHit { condition: 25, health_percent: 10.0, damage, points }), more: HitMore::default() };
        let damage = |h: RelayedHit| h.limb.unwrap().damage;
        assert_eq!(damage(clamp_limb(hit(1e9, false), 40.0)), 40.0);
        assert_eq!(damage(clamp_limb(hit(35.0, false), 40.0)), 35.0, "a multiplier above 1 still works");
        assert_eq!(damage(clamp_limb(hit(-5.0, false), 40.0)), 0.0);
        assert_eq!(damage(clamp_limb(hit(1e9, true), 40.0)), 1e9, "condition points are not a share");
    }

    #[test]
    fn a_hit_goes_over_the_link_and_back() {
        let limb = fnv_game::combat::LimbHit { condition: 27, health_percent: 15.5, damage: 33.25, points: true };
        for h in [
            RelayedHit {
                target: FormId(0x100),
                dealt: 12.5,
                weapon: Some(FormId(0x200)),
                location: 2,
                critical: true,
                power: true,
                limb: Some(limb),
                more: HitMore { ammo: Some(FormId(0x210)), blast: Some(FormId(0x230)), poison: Some(FormId(0x220)), sneak_attack: true, hit_pos: Some([10.0, -20.5, 64.0]), hit_dir: Some([0.0, 1.0, 0.0]) },
            },
            RelayedHit { target: FormId(7), dealt: 0.0, weapon: None, location: -1, critical: false, power: false, limb: None, more: HitMore { blast: Some(FormId(0x230)), ..HitMore::default() } },
            RelayedHit { target: FormId(7), dealt: 0.0, weapon: None, location: -1, critical: false, power: false, limb: None, more: HitMore::default() },
        ] {
            let v = hit_view(&h);
            assert_eq!(v.weapon, h.weapon.map_or(0, |w| w.0));
            assert_eq!(format!("{:?}", relayed_hit(&v)), format!("{h:?}"));
        }
    }

    #[test]
    fn overhead_uses_the_character_unless_a_username_is_set() {
        assert_eq!(overhead_name(None, "Six", false), "Six");
        assert_eq!(overhead_name(Some("Boone"), "Six", false), "Boone");
        assert_eq!(overhead_name(Some("Courier"), "Six", false), "Courier");
        assert_eq!(overhead_name(Some("Boone"), "Six", true), "Six");
    }

    #[test]
    fn a_hosts_stand_in_uses_the_look_name_while_the_lobby_keeps_the_join_name() {
        let mut peer = Peer { name: "Courier".into(), ..Peer::default() };
        let mut stand_in = peer.world_name().to_owned();
        assert_eq!(stand_in, "Courier");

        peer.character = Some("Renamed character".into());
        peer.update_stand_in_name(&mut stand_in);
        assert_eq!(stand_in, "Renamed character");
        assert_eq!(peer.name, "Courier");

        peer.character = None;
        peer.update_stand_in_name(&mut stand_in);
        assert_eq!(stand_in, "Courier");
    }

    #[test]
    fn a_look_goes_over_the_link_and_back() {
        let l = Look {
            race: FormId(0x19),
            female: true,
            hair: Some(FormId(0x0004_2A1B)),
            hair_color: Some([120, 80, 40]),
            eyes: None,
            head_parts: vec![FormId(0x1234)],
            fggs: (0..50).map(|i| i as f32 * 0.1).collect(),
            fgga: vec![-0.5; 30],
            fgts: (0..50).map(|i| -(i as f32)).collect(),
        };
        let name = "\u{d1}".repeat(40);
        let b = encode_look(Some(&l), &name);
        assert!(b.len() <= net::LOOK_MAX, "{} bytes", b.len());
        // Cut to whole characters within NAME_MAX bytes.
        assert_eq!(decode_look(&b), Some((Some(l.clone()), "\u{d1}".repeat(NAME_MAX / 2))));
        assert_eq!(decode_look(&encode_look(None, "")), Some((None, String::new())));
        assert_eq!(decode_look(&encode_look(None, "Cass")), Some((None, "Cass".into())));
        // A look from a game that sends no name.
        assert_eq!(decode_look(&look_only(Some(&l))), Some((Some(l), String::new())));
        assert_eq!(decode_look(&b[..b.len() - 1]), None);
        assert_eq!(decode_look(&[9]), None);
    }

    #[test]
    fn players_are_named_by_slot_until_their_names_arrive() {
        assert_eq!(label(0, ""), "The host");
        assert_eq!(label(2, ""), "Player 3");
        assert_eq!(label(2, "Boone"), "Boone");
    }

    #[test]
    fn an_item_is_one_of_the_carried_records() {
        assert!(ITEM_SIGS.contains(b"WEAP") && ITEM_SIGS.contains(b"CMNY") && ITEM_SIGS.contains(b"IMOD"));
        assert!(!ITEM_SIGS.contains(b"STAT") && !ITEM_SIGS.contains(b"NPC_"));
    }
}
