//! Test aids for the online path in one game, so a smoke run needs no second game and no
//! internet (docs/design/coop-networking.md §12, docs/design/coop-lobby-browser.md §9):
//!
//! - `NVF_COOP_SIGNAL=local`: the matchmaking service runs inside this game
//!   (`nvf_signal_server`, the stand-in with the Worker's rules) on a loopback port, and the
//!   game uses it as if `NVF_COOP_SIGNAL=http://127.0.0.1:<port>` had been given.
//!   Its lobbies live only as long as this process.
//! - `NVF_COOP_TEST_GUEST=<name>`: once the host's lobby has its online code, a guest with no
//!   window joins it from this process (with the host's password, if any) through the
//!   service, its checks and its encrypted session, as a second game would, with a key of
//!   its own.
//! - `NVF_COOP_TEST_GUEST_CHARACTER=<hex>`: the test guest shares quest progress as that
//!   character (a join choice, `nvf_coop::progress::Progress::JointChoice`) and stands in the
//!   host's place, `NVF_COOP_TEST_GUEST_OFFSET=<x>,<y>` units from the host's feet (default
//!   800,0), so a host that saves and loads again can be seen giving the character its place
//!   back (`super::places`).
//! - `NVF_COOP_TEST_GUEST_EMOTE=<world hex>,<x>,<y>,<z>,<from s>,<to s>,<emote id>,<phase>,<step>`:
//!   the test guest stands at that place and plays that emote from `from` to `to` seconds
//!   after it is welcomed (its clip time runs on), so the host's smoke run can check the
//!   puppet it draws for the guest plays it (`emote_play::puppets`).
//! - `NVF_COOP_TEST_PICKUP=<reference hex>[,<after s>]`: this game's player picks up that
//!   world reference (a dropped item, say `FF000001`) through the normal pickup path
//!   (`nvf_play::activate::ActivateNext`: as if Activate were pressed on it, whatever the
//!   crosshair finds), once it lies in this game's world and `after` seconds of real time
//!   have passed. Once. A guest's pickup then goes to the host as any other (the host
//!   confirms it, `Loose::Granted`), so a two-player run can exercise the pickup.
//! - `NVF_COOP_TEST_GUEST_AT=<worldspace FormID>:<x>:<y>:<z>[:<yaw degrees>]`: the test guest
//!   stands there outdoors (its state is sent), so the host has another player to draw, to
//!   find on the maps and to travel to; without it the guest sends no state.
//! - `NVF_COOP_TEST_GUEST_WALK=<x>:<y>:<z>:<radius>:<seconds>`: once let in, the guest walks a
//!   circle of that radius round (x, y, z) in a lap of that many seconds, so its stand-in
//!   moves in the host's world (a check of what holds a view while the world goes on).
//! - `NVF_COOP_TEST_GUEST_DOWN=<from>:<to>`: from `from` to `to` seconds after it is let in,
//!   the guest says it is down (`flag::DOWN`); after, up again as a revived player is, so the
//!   host's run can check the downed stand-in stays in its world and is drawn (#6095).
//! - `NVF_COOP_TEST_GUEST_RELOAD=<seconds>`: that long after it was let in, the test guest
//!   restarts with the same key (a guest's load restarts its game) and goes straight back
//!   to the host's address, as the game does: it is in again with no second ask.
//!
//! Log: `co-op test pickup: ...`, `co-op: test aid NVF_COOP_SIGNAL=local: the matchmaking service runs in this game at
//! <url>`, `co-op test guest: <name> welcomed as player <n>[ again]`, `co-op test guest: <name> restarts, as a guest's load does`, `co-op test guest: <name>
//! failed to join: <why>`, `co-op test guest: <name> was told its place: <what>`.

use std::sync::OnceLock;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use nvf_coop::net::{EmoteState, Place, PlayerState, Session};
use nvf_coop::noise::Identity;
use nvf_coop::online::OnlineEvent;
use nvf_coop::stack::{self, Stack};

/// The test guest's name; unset: none.
const GUEST_ENV: &str = "NVF_COOP_TEST_GUEST";
/// The character the test guest shares quest progress as, and where it stands.
const CHARACTER_ENV: &str = "NVF_COOP_TEST_GUEST_CHARACTER";
const OFFSET_ENV: &str = "NVF_COOP_TEST_GUEST_OFFSET";
/// `NVF_COOP_TEST_GUEST_EMOTE`: where the test guest stands and which emote it plays.
const GUEST_EMOTE_ENV: &str = "NVF_COOP_TEST_GUEST_EMOTE";
/// `NVF_COOP_TEST_GUEST_RELOAD=<seconds>`: the test guest restarts that long after it was let in
/// and goes straight back to the host with the same key, as a guest whose load restarts its
/// game does.
const RELOAD_ENV: &str = "NVF_COOP_TEST_GUEST_RELOAD";
/// Where the test guest stands (module notes).
const AT_ENV: &str = "NVF_COOP_TEST_GUEST_AT";

/// The test guest's place from `NVF_COOP_TEST_GUEST_AT`: `<world hex>:<x>:<y>:<z>[:<yaw>]`.
fn guest_state(spec: &str) -> Option<nvf_coop::net::PlayerState> {
    let mut it = spec.split(':').map(str::trim);
    let world = u32::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok()?;
    let mut n = || it.next().and_then(|v| v.parse::<f32>().ok());
    let feet = [n()?, n()?, n()?];
    let yaw = n().unwrap_or(0.0).to_radians();
    Some(nvf_coop::net::PlayerState::at(nvf_coop::net::Place::Exterior(world), feet, yaw))
}

/// `NVF_COOP_TEST_PICKUP`: which reference this game's player picks up, and when.
const PICKUP_ENV: &str = "NVF_COOP_TEST_PICKUP";

/// `NVF_COOP_TEST_PICKUP` read: the reference and the seconds to wait (None: unset or not
/// `<hex>[,<seconds>]`).
fn parse_pickup(text: &str) -> Option<(u32, f32)> {
    let mut f = text.split(',').map(str::trim);
    let reference = u32::from_str_radix(f.next()?.trim_start_matches("0x"), 16).ok()?;
    let after = match f.next() {
        Some(a) => a.parse::<f32>().ok().filter(|a| a.is_finite() && *a >= 0.0)?,
        None => 0.0,
    };
    f.next().is_none().then_some((reference, after))
}

fn pickup_env() -> &'static Option<(u32, f32)> {
    static PICKUP: OnceLock<Option<(u32, f32)>> = OnceLock::new();
    PICKUP.get_or_init(|| std::env::var(PICKUP_ENV).ok().and_then(|t| parse_pickup(&t)))
}

/// Whether the aid is asked for (its system runs only then).
pub(super) fn pickup_wanted() -> bool {
    pickup_env().is_some()
}

/// `NVF_COOP_TEST_PICKUP`: queue the activation of the reference once it lies here.
pub(super) fn test_pickup(real: Res<Time<Real>>, sim: Res<nvf_play::sim::SimState>, next: Option<ResMut<nvf_play::activate::ActivateNext>>, mut done: Local<bool>) {
    let (Some((reference, after)), Some(mut next)) = (*pickup_env(), next) else { return };
    if *done {
        return;
    }
    if queue_pickup(&sim, &mut next, reference, after, real.elapsed_secs()) {
        *done = true;
    }
}

/// Queue the activation of `reference` if it lies in `sim`'s world and `now` is `after`
/// or later, and none is queued; whether it was queued.
fn queue_pickup(sim: &nvf_play::sim::SimState, next: &mut nvf_play::activate::ActivateNext, reference: u32, after: f32, now: f32) -> bool {
    let lying = sim.world.peek(fnv_sim::FormId(reference)).is_some_and(|s| !s.deleted() && s.enabled());
    if now < after || !lying || next.0.is_some() {
        return false;
    }
    next.0 = Some(reference);
    info!("co-op test pickup: {reference:#010X} picked up through the normal pickup path ({PICKUP_ENV})");
    true
}

/// How long the test guest tries to get in; once in, it stays for the rest of the run.
const GUEST_TRIES_FOR: Duration = Duration::from_secs(60);
static LOCAL: OnceLock<Option<nvf_signal_server::Server>> = OnceLock::new();
#[cfg(test)]
static LOCAL_BIND_ATTEMPTS: AtomicUsize = AtomicUsize::new(0);

/// Resolve the service on demand [design]. The loopback listener for the smoke test
/// starts on the first request from an explicit online Co-op action.
pub(super) fn service() -> Option<String> {
    let service = nvf_coop::signal_io::service()?;
    if !service.eq_ignore_ascii_case("local") {
        return Some(service);
    }
    LOCAL.get_or_init(start_local_service).as_ref().map(|server| format!("http://{}", server.addr))
}

fn start_local_service() -> Option<nvf_signal_server::Server> {
    // No STUN servers: loopback needs none, and a smoke run does not reach the internet.
    let cfg = nvf_signal_server::deployment_config(nvf_coop::net::FAMILY, Vec::new());
    #[cfg(test)]
    LOCAL_BIND_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
    match nvf_signal_server::Server::start(std::net::SocketAddr::from(([127, 0, 0, 1], 0)), cfg) {
        Ok(server) => {
            let url = format!("http://{}", server.addr);
            info!("co-op: test aid {}=local: the matchmaking service runs in this game at {url}", nvf_coop::signal_io::SERVICE_ENV);
            Some(server)
        }
        Err(e) => {
            warn!("co-op: test aid {}=local: cannot listen on loopback: {e}", nvf_coop::signal_io::SERVICE_ENV);
            None
        }
    }
}

/// The test guest's emote: where it stands, when it plays (seconds after the welcome) and what.
#[derive(Debug, PartialEq)]
struct GuestEmote {
    world: u32,
    feet: [f32; 3],
    from: f32,
    to: f32,
    id: u8,
    phase: u8,
    step: u8,
}

impl GuestEmote {
    fn parse(text: &str) -> Option<Self> {
        let f: Vec<&str> = text.split(',').map(str::trim).collect();
        let [world, x, y, z, from, to, id, phase, step] = f[..] else { return None };
        Some(Self {
            world: u32::from_str_radix(world.trim_start_matches("0x"), 16).ok()?,
            feet: [x.parse().ok()?, y.parse().ok()?, z.parse().ok()?],
            from: from.parse().ok()?,
            to: to.parse().ok()?,
            id: id.parse().ok()?,
            phase: phase.parse().ok()?,
            step: step.parse().ok()?,
        })
    }

    /// The state it sends `age` seconds after the welcome: standing there, emoting between
    /// `from` and `to` with the clip time running from `from`.
    fn state(&self, age: f32) -> PlayerState {
        let mut s = PlayerState::at(Place::Exterior(self.world), self.feet, 0.0);
        if (self.from..self.to).contains(&age) {
            s.emote = EmoteState { id: self.id, variant: 0, phase: self.phase, step: self.step, t: age - self.from };
        }
        s
    }
}

/// `NVF_COOP_TEST_GUEST`: the host's lobby has `code`; a guest joins it on a thread.
pub(super) fn join_as_test_guest(code: &str, password: &str, load_order: &str) {
    let Some(name) = std::env::var(GUEST_ENV).ok().filter(|n| !n.trim().is_empty()) else { return };
    let Some(service) = service() else {
        warn!("co-op test guest: no matchmaking service");
        return;
    };
    let Some(code) = nvf_signal::code::Code::parse(code) else { return };
    let (password, load_order, edition) = (password.to_string(), load_order.to_string(), super::connect::edition());
    let character = std::env::var(CHARACTER_ENV).ok().and_then(|v| u64::from_str_radix(v.trim(), 16).ok()).filter(|c| *c != 0);
    let offset: [f32; 2] = std::env::var(OFFSET_ENV)
        .ok()
        .and_then(|v| v.split_once(',').and_then(|(x, y)| Some([x.trim().parse().ok()?, y.trim().parse().ok()?])))
        .unwrap_or([800.0, 0.0]);
    let reload_after = std::env::var(RELOAD_ENV).ok().and_then(|v| v.trim().parse::<u64>().ok()).map(Duration::from_secs);
    let spawned = std::thread::Builder::new().name("coop-test-guest".into()).spawn(move || {
        let me = Identity::generate();
        let token = stack::token_of(&me.public());
        // A reload (`NVF_COOP_TEST_GUEST_RELOAD`): the game starts again after a while, as a
        // guest's load does, and joins the same lobby with the same key.
        let rounds = if reload_after.is_some() { 2 } else { 1 };
        // The way straight back to the host, as the game hands it to the run a load starts.
        let mut resume: Option<stack::Resume> = None;
        for round in 0..rounds {
            let made = match resume.take() {
                Some(r) => nvf_coop::sockets::Sockets::guest_on(&[r.host], r.v4.unwrap_or(0), r.v6.unwrap_or(0)).map(|socks| {
                    info!("co-op test guest: {name} goes straight back to the host at {}", r.host);
                    (Stack::guest_again(socks, me.clone(), r.host_key), r.host)
                }),
                None => Stack::join_online(
                    &service,
                    code,
                    &name,
                    nvf_coop::online::GuestProfile { load_order_hash: &load_order, plugins: &[], edition: &edition },
                    &password,
                    me.clone(),
                ).map(|s| (s, stack::ONLINE_HOST)),
            };
            let ((st, control), host_addr) = match made {
                Ok(s) => s,
                Err(e) => {
                    warn!("co-op test guest: cannot open a socket: {e}");
                    return;
                }
            };
            let admission = st.admission();
            let mut guest = Session::join_on(Box::new(st), Box::new(admission), &[host_addr], 0, &name, token);
            let emote = std::env::var(GUEST_EMOTE_ENV).ok().and_then(|t| GuestEmote::parse(&t));
            let start = Instant::now();
            let mut welcomed: Option<Instant> = None;
            let menu_window = std::env::var("NVF_COOP_TEST_GUEST_MENU").ok().and_then(|v| window(&v));
            let down_window = std::env::var("NVF_COOP_TEST_GUEST_DOWN").ok().and_then(|v| window(&v));
            let walk: Option<[f32; 5]> = std::env::var("NVF_COOP_TEST_GUEST_WALK").ok().and_then(|v| {
                let n: Vec<f32> = v.split(':').filter_map(|p| p.trim().parse().ok()).collect();
                <[f32; 5]>::try_from(n).ok().filter(|w| w[4] > 0.0)
            });
            let mut last_walk = Instant::now();
            let mut sent: Option<(bool, bool)> = None;
            let mut host_at: Option<nvf_coop::net::PlayerState> = None;
            let mut chosen = false;
            let initial_state = std::env::var(AT_ENV).ok().and_then(|v| guest_state(&v));
            // Seed the position once. Reapplying it every tick would clear the menu
            // and down flags between window transitions.
            if let Some(state) = initial_state {
                guest.set_state(state);
            }
            loop {
                let now = Instant::now();
                guest.tick(now);
                for e in guest.take_events() {
                    match e {
                        nvf_coop::net::Event::State { id: 0, state } => host_at = Some(state),
                        nvf_coop::net::Event::Reliable { id: 0, item } => {
                            if let Some(nvf_coop::progress::Item::Progress(nvf_coop::progress::Progress::For { what, .. })) =
                                nvf_coop::progress::from_host(0, &item)
                            {
                                info!("co-op test guest: {name} was told its place: {what:?}");
                            }
                        }
                        _ => {}
                    }
                }
                // Stands near the host's place, as a guest that was there would be seen.
                if let (Some(h), Some(_)) = (host_at, character) {
                    let feet = [h.feet[0] + offset[0], h.feet[1] + offset[1], h.feet[2]];
                    guest.set_state(nvf_coop::net::PlayerState::at(h.place, feet, h.yaw));
                }
                if let (Some(c), Some(_), false, Some(_)) = (character, welcomed, chosen, host_at) {
                    let choice = nvf_coop::progress::Progress::JointChoice { character: c, on: true, sat_out: 0 };
                    chosen = guest.send_reliable(None, choice.encode());
                }
                for e in control.events() {
                    if let OnlineEvent::Failed(why) = e {
                        match welcomed {
                            // The host's lobby closing at the end of the run.
                            Some(_) => info!("co-op test guest: {name} is out: {why}"),
                            None => warn!("co-op test guest: {name} failed to join: {why}"),
                        }
                        return;
                    }
                }
                // `NVF_COOP_TEST_GUEST_MENU=<from>:<to>`: from `from` to `to` seconds after it is let
                // in, the guest says it is in a menu; before and after, in play.
                if let Some(at) = welcomed {
                    let secs = (now - at).as_secs_f32();
                    let in_menu = menu_window.is_some_and(|(from, to)| secs >= from && secs < to);
                    let down = down_window.is_some_and(|(from, to)| secs >= from && secs < to);
                    if sent != Some((in_menu, down)) {
                        let mut state = initial_state.unwrap_or_else(|| nvf_coop::net::PlayerState::at(nvf_coop::net::Place::Exterior(0x000D_A726), [0.0, 0.0, 100.0], 0.0));
                        if in_menu {
                            state.more |= nvf_coop::net::more_flag::IN_MENU;
                        }
                        if down {
                            state.flags |= nvf_coop::net::flag::DOWN;
                        }
                        guest.set_state(state);
                        if sent.is_none_or(|(m, _)| m != in_menu) {
                            info!("co-op test guest: {name} is {} a menu", if in_menu { "in" } else { "not in" });
                        }
                        if down_window.is_some() && sent.is_none_or(|(_, d)| d != down) {
                            info!("co-op test guest: {name} is {}", if down { "down" } else { "up" });
                        }
                        sent = Some((in_menu, down));
                    }
                }
                if let (Some(at), Some([cx, cy, cz, r, lap])) = (welcomed, walk) {
                    if last_walk.elapsed() >= Duration::from_millis(100) {
                        last_walk = Instant::now();
                        let secs = (now - at).as_secs_f32();
                        let a = std::f32::consts::TAU * secs / lap;
                        let (feet, yaw) = ([cx + r * a.cos(), cy + r * a.sin(), cz], (-a.sin()).atan2(a.cos()));
                        let mut state = nvf_coop::net::PlayerState::at(nvf_coop::net::Place::Exterior(0x000D_A726), feet, yaw);
                        if menu_window.is_some_and(|(from, to)| secs >= from && secs < to) {
                            state.more |= nvf_coop::net::more_flag::IN_MENU;
                        }
                        guest.set_state(state);
                    }
                }
                match (welcomed, guest.id()) {
                    (None, Some(id)) => {
                        let again = if round > 0 { " again" } else { "" };
                        info!("co-op test guest: {name} welcomed as player {}{again}", id + 1);
                        welcomed = Some(now);
                    }
                    (None, None) if now - start >= GUEST_TRIES_FOR => {
                        warn!("co-op test guest: {name} was not let in within {} s", GUEST_TRIES_FOR.as_secs());
                        return;
                    }
                    (Some(at), _) if round == 0 && reload_after.is_some_and(|r| now - at >= r) => {
                        info!("co-op test guest: {name} restarts, as a guest's load does");
                        resume = control.resume();
                        break;
                    }
                    _ => {}
                }
                if let (Some(e), Some(at)) = (&emote, welcomed) {
                    guest.set_state(e.state((now - at).as_secs_f32()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // The game ends without a goodbye to the host; the service is told it left.
            drop(guest);
        }
    });
    if let Err(e) = spawned {
        warn!("co-op test guest: cannot start its thread: {e}");
    }
}

/// A test aid's `<from>:<to>` seconds.
fn window(v: &str) -> Option<(f32, f32)> {
    let (from, to) = v.split_once(':')?;
    Some((from.trim().parse::<f32>().ok()?, to.trim().parse::<f32>().ok()?))
}

#[cfg(test)]
mod at_tests {
    use super::*;

    #[test]
    fn the_test_guests_place_is_a_worldspace_and_a_spot() {
        let s = guest_state("000DA726:-67700:1400:9000:90").expect("a place");
        assert_eq!(s.place, nvf_coop::net::Place::Exterior(0x000D_A726));
        assert_eq!(s.feet, [-67700.0, 1400.0, 9000.0]);
        assert!((s.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(guest_state("000DA726:1:2").is_none(), "a z is needed");
        assert!(guest_state("zz:1:2:3").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coop::{browse, connect, leave, Config, Coop, CoopPlugin};
    use nvf_coop::code::{Lobby, DEFAULT_PORT};
    use std::net::Ipv4Addr;

    // Give each test its own service selector and OnceLock, even when the suite runs in parallel.
    fn in_local_service_process(test: &str, run: impl FnOnce()) {
        const CHILD: &str = "NVF_COOP_LOCAL_SERVICE_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            assert_eq!(nvf_coop::signal_io::service().as_deref(), Some("local"));
            run();
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test, "--exact", "--include-ignored", "--nocapture"])
            .env(CHILD, "1")
            .env(nvf_coop::signal_io::SERVICE_ENV, "local")
            .env(connect::KEY_ENV, Identity::generate().to_text())
            .env("NO_PROXY", "127.0.0.1")
            .env_remove(connect::HOST_ENV)
            .env_remove(leave::NO_LOBBY_ENV)
            // Tests in this process carry a join or a way back across a load in the
            // environment for a moment; the child must not start with one.
            .env_remove(crate::coop::JOIN_ENV)
            .env_remove(crate::coop::RESUME_ENV)
            .output()
            .expect("run the local service test in isolation");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    }

    #[test]
    fn a_failed_guest_handoff_retries_the_saved_address() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::coop::{carry_join, carry_resume, hand_over_on_load};

        in_local_service_process("coop::test_service::tests::a_failed_guest_handoff_retries_the_saved_address", || {
            let code = "127.0.0.1:27015";
            let resume = stack::Resume { host: code.parse().unwrap(), host_key: Identity::generate().public(), v4: None, v6: None };
            carry_join(code, "");
            carry_resume(Some(resume));
            let mut coop = Coop::new("Guest".into());
            coop.joined_code = Some(code.into());
            coop.handed_off = true;
            let mut app = App::new();
            app.insert_resource(coop).init_resource::<crate::handoff::Handoff>();
            app.world_mut().run_system_once(hand_over_on_load).unwrap();

            let coop = app.world().resource::<Coop>();
            assert!(!coop.handed_off);
            assert_eq!(coop.going_back, Some((code.into(), resume.host)));
            // Kept on without a link, so a next load that fails retries as well.
            assert!(coop.session_seen);
        });
    }

    #[test]
    fn a_second_load_before_the_host_answered_keeps_the_way_back() {
        use crate::coop::{carried_resume, hand_over_join, Joining};

        in_local_service_process("coop::test_service::tests::a_second_load_before_the_host_answered_keeps_the_way_back", || {
            let code = "127.0.0.1:27015";
            let resume = stack::Resume { host: code.parse().unwrap(), host_key: Identity::generate().public(), v4: Some(50123), v6: None };
            // Still asking at the address, and fallen back to the code.
            for going_back in [Some((code.to_string(), resume.host)), None] {
                let mut coop = Coop::new("Guest".into());
                coop.joined_code = Some(code.into());
                coop.carried = Some((code.into(), resume));
                coop.going_back = going_back;
                coop.joining = Joining::Finding;
                coop.finding_since = Some(1.0);
                hand_over_join(&mut coop);

                assert_eq!(carried_resume(), Some(resume));
                assert!(coop.handed_off);
                assert_eq!(coop.going_back, None);
                assert!(coop.joining == Joining::Idle);
                assert_eq!(coop.finding_since, None);
            }
        });
    }

    #[test]
    fn only_an_unanswered_run_of_the_same_lobby_passes_the_old_way_back_on() {
        use crate::coop::resume_to_carry;

        let old = stack::Resume { host: "203.0.113.7:27015".parse().unwrap(), host_key: [1; 32], v4: Some(1), v6: None };
        let new = stack::Resume { v4: Some(2), ..old };
        let carried = ("K7Q-M2X".to_string(), old);
        assert_eq!(resume_to_carry(Some(new), true, "K7Q-M2X", Some(&carried)), Some(new));
        assert_eq!(resume_to_carry(None, false, "K7Q-M2X", Some(&carried)), Some(old));
        assert_eq!(resume_to_carry(None, true, "K7Q-M2X", Some(&carried)), None, "welcomed through a relay");
        assert_eq!(resume_to_carry(None, false, "ABC-DEF", Some(&carried)), None, "another lobby");
    }

    #[test]
    fn lobby_ended_startup_discards_a_carried_guest_route() {
        use crate::coop::{carried_join, carried_resume, carry_join, carry_resume};

        in_local_service_process("coop::test_service::tests::lobby_ended_startup_discards_a_carried_guest_route", || {
            let code = "127.0.0.1:27015";
            let resume = stack::Resume { host: code.parse().unwrap(), host_key: Identity::generate().public(), v4: None, v6: None };
            carry_join(code, "");
            carry_resume(Some(resume));
            std::env::set_var(leave::NO_LOBBY_ENV, "1");
            let mut app = App::new();
            app.add_plugins(CoopPlugin(Config { host: None, join: None, name: "Guest".into() }));
            assert!(app.world().resource::<Coop>().link.is_none());
            assert!(carried_join().is_none() && carried_resume().is_none());
        });
    }

    fn check_solo_and_direct_joins() {
        let start = |join| {
            let mut app = App::new();
            app.add_plugins(CoopPlugin(Config { host: None, join, name: "Local service test".into() }));
            app
        };
        let solo = start(None);
        assert!(solo.world().resource::<Coop>().link.is_none());
        assert_eq!(LOCAL_BIND_ATTEMPTS.load(Ordering::Relaxed), 0, "solo startup must never try to bind the matchmaking listener");

        let loopback_code = Lobby::ip(Ipv4Addr::LOCALHOST, DEFAULT_PORT).encode();
        for join in [format!("127.0.0.1:{DEFAULT_PORT}"), loopback_code] {
            let app = start(Some(join));
            let coop = app.world().resource::<Coop>();
            assert!(coop.is_guest(), "direct startup opened a guest connection");
            assert!(coop.link.as_ref().unwrap().local_addr().unwrap().ip().is_loopback());
            assert_eq!(LOCAL_BIND_ATTEMPTS.load(Ordering::Relaxed), 0, "direct loopback must never try to bind the matchmaking listener");
        }
    }

    #[test]
    fn the_test_pickup_names_a_reference_and_when() {
        assert_eq!(parse_pickup("FF000001"), Some((0xFF00_0001, 0.0)));
        assert_eq!(parse_pickup("0xFF000001, 2.5"), Some((0xFF00_0001, 2.5)));
        assert_eq!(parse_pickup(""), None);
        assert_eq!(parse_pickup("zz"), None);
        assert_eq!(parse_pickup("FF000001,-1"), None);
        assert_eq!(parse_pickup("FF000001,1,2"), None);
    }

    #[test]
    fn the_test_pickup_queues_the_activation_once_the_item_lies_here() {
        let mut sim = nvf_play::sim::SimState {
            forms: Box::leak(Box::new(fnv_sim::forms::FormStore::default())),
            refs: Box::leak(Box::new(fnv_sim::RefTable::default())),
            world: fnv_sim::World::new(Box::leak(Box::new(fnv_sim::forms::FormStore::default())), Box::leak(Box::new(fnv_sim::RefTable::default())), fnv_sim::SimConfig::default()),
        };
        let mut next = nvf_play::activate::ActivateNext(None);
        // Not here yet: nothing queued.
        assert!(!queue_pickup(&sim, &mut next, 0xFF00_0001, 0.0, 1.0));
        assert_eq!(next.0, None);
        // Here but too early.
        sim.world.set_enabled(fnv_sim::FormId(0xFF00_0001), true).ok();
        assert!(!queue_pickup(&sim, &mut next, 0xFF00_0001, 5.0, 1.0));
    }

    #[test]
    fn the_test_guests_emote_runs_from_its_start_to_its_end() {
        let e = GuestEmote::parse("0xDA726,-68300,4800,8700,2,8,3,1,0").unwrap();
        assert_eq!(e, GuestEmote { world: 0xDA726, feet: [-68300.0, 4800.0, 8700.0], from: 2.0, to: 8.0, id: 3, phase: 1, step: 0 });
        assert_eq!(e.state(1.0).emote, EmoteState::default(), "not yet");
        assert_eq!(e.state(4.5).emote, EmoteState { id: 3, variant: 0, phase: 1, step: 0, t: 2.5 }, "its clip time runs on");
        assert_eq!(e.state(8.0).emote, EmoteState::default(), "ended");
        assert_eq!(e.state(4.5).place, Place::Exterior(0xDA726));
        assert!(GuestEmote::parse("0xDA726,1,2,3").is_none());
    }

    #[test]
    fn local_signal_selection_leaves_solo_and_direct_loopback_listener_free() {
        in_local_service_process("coop::test_service::tests::local_signal_selection_leaves_solo_and_direct_loopback_listener_free", check_solo_and_direct_joins);
    }

    #[test]
    #[cfg_attr(windows, ignore = "explicitly starts a live TCP matchmaking listener")]
    fn explicit_online_browse_starts_the_local_signal_listener() {
        in_local_service_process("coop::test_service::tests::explicit_online_browse_starts_the_local_signal_listener", || {
            check_solo_and_direct_joins();
            let job = browse::start(&Default::default()).expect("Browse uses the selected local service");
            let server = LOCAL.get().and_then(Option::as_ref).expect("Browse started the matchmaking listener");
            assert_eq!(LOCAL_BIND_ATTEMPTS.load(Ordering::Relaxed), 1);
            assert!(server.addr.ip().is_loopback());
            let answer = job.into_inner().unwrap().recv_timeout(Duration::from_secs(5)).expect("local Browse response").expect("successful HTTP response");
            assert!(answer.lobbies.is_empty());
        });
    }
}
