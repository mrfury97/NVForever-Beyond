//! Co-op's connections (docs/design/coop-networking.md): a host's lobby and a guest's join
//! over the internet transport (`nvf_coop::stack`), this game's key pair, the lobby's code
//! (an online code from the matchmaking service, else a code of the host's address with
//! the router asked to open the port), and what the service says.
//!
//! **Off by default.** Nothing here runs until a lobby is created or joined (the Co-op
//! switch, or `--host` / `--join`), so single player opens no socket [design].
//!
//! **A load keeps the lobby.** A load starts the game again (`crate::handoff`): a host's run
//! hands its port to the new run ([`hand_over`]), which hosts on it again with the same
//! key, the same code (an online code taken back from the service with the lobby's
//! secret, `host_again`) and the same choices when matchmaking state survives the restart,
//! so the guests' sessions start again (`nvf_coop::noise`, a host started again) [design].
//! Before it goes, the old run tells its guests it is loading a save (`Link::hand_over`,
//! `nvf_coop::net::Msg::Restarting`): each guest's corner says so, it waits for the new
//! run, and once welcomed back it is taken beside the host again (`super::rejoin`) (#5908).
//!
//! Log: `co-op: hosting on UDP port <p> (encrypted; this game's key <fp>)`, `co-op: lobby
//! code <code> ...`, `co-op: joining ...`, `co-op: online: <note>`, `co-op: <name> asks to
//! join ...`, `co-op: a load restarts the game: the lobby goes with it (port <p>)`, `co-op:
//! the guests are told the host is loading a save`, `co-op: the lobby the load handed over
//! could not be opened again: <why>`, `co-op:
//! the online lobby <code> again, through <service>`, and the online checks' own `co-op
//! connect: ...` line (`nvf_coop::online`).

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;

use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use nvf_coop::code::Lobby;
use nvf_coop::net::{Link, Session};
use nvf_coop::noise::Identity;
use nvf_coop::online::{HostInfo, OnlineEvent};
use nvf_play::lobby::HostOptions;
use nvf_coop::reach::{self, Reach};
use nvf_coop::sockets::{Scope, Sockets};
use nvf_coop::stack::{self, Control, Stack};
use nvf_play::lobby::Joining;

use super::{Coop, DEFAULT_PORT};

/// The file in a game's home that keeps its co-op key pair: the private key, then the
/// public key, in hex. The host knows a returning player by its key.
const KEY_FILE: &str = "coop-identity.key";
/// A test aid: this run's key pair (as the file keeps it), so two games on one PC are two
/// players.
pub const KEY_ENV: &str = "NVF_COOP_KEY";

/// This game's co-op key pair: [`KEY_ENV`]'s, else the one its home keeps
/// ([`KEY_FILE`]), else a new one, kept there.
pub(super) fn identity() -> Identity {
    if let Some(id) = std::env::var(KEY_ENV).ok().and_then(|t| Identity::from_text(&t)) {
        return id;
    }
    let file = fnv_install::EngineHome::default_root().map(|h| h.join(KEY_FILE));
    if let Some(id) = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| Identity::from_text(&t)) {
        return id;
    }
    let id = Identity::generate();
    if let Some(f) = &file {
        if let Err(e) = std::fs::create_dir_all(f.parent().unwrap_or(f)).and_then(|()| std::fs::write(f, format!("{}\n", id.to_text()))) {
            warn!("co-op: cannot keep this game's key in {}: {e} (a new one each run)", f.display());
        }
    }
    id
}

/// A host's lobby across the restarts loads cause: its port, its code, the online lobby's
/// secret (never written to a file), whether the router opened the port, and the host's
/// choices (`1` lists it; its title and password).
pub const HOST_ENV: &str = "NVF_COOP_HOST";
pub const CODE_ENV: &str = "NVF_COOP_CODE";
pub const SECRET_ENV: &str = "NVF_COOP_SECRET";
pub const OPENED_ENV: &str = "NVF_COOP_OPENED";
pub const PUBLIC_ENV: &str = "NVF_COOP_PUBLIC";
pub const TITLE_ENV: &str = "NVF_COOP_TITLE";
pub const PASSWORD_ENV: &str = "NVF_COOP_PASSWORD";

/// The load order's hash and ordered plugin list, given to the matchmaking service and LAN
/// pre-join diagnostics (`nvf_coop::online`, `nvf_coop::net`), plus the plugin count and this
/// game's store edition: all without the record-less store files at its end (`super::edition`, #8026).
static LOAD_ORDER: std::sync::OnceLock<(String, Vec<String>, String)> = std::sync::OnceLock::new();

/// Note the load order (main.rs, once the plugins are opened).
pub fn set_load_order(plugins: &[super::edition::LoadOrderEntry]) {
    let c = super::edition::compared(plugins);
    for f in &c.left_out {
        info!("co-op: {f} is a store edition's own file with no records: left out of the load-order check (edition {})", c.edition);
    }
    for f in &c.kept {
        info!("co-op: {f} is a store edition's own file, but plugins load after it (their form IDs follow its slot): kept in the load-order check");
    }
    let _ = LOAD_ORDER.set((load_order_hash(&c.plugins), c.plugins, c.edition));
}

/// FNV-1a (64-bit) of the plugins' names, lower case, one per line, in order, in hex: the same
/// load order gives the same hash on every PC [design].
fn load_order_hash(plugins: &[String]) -> String {
    format!("{:016x}", nvf_coop::join_error::load_order_hash_u64(plugins))
}

/// This game's load order hash (empty before the plugins are opened).
pub(super) fn load_order() -> String {
    LOAD_ORDER.get().map(|(h, _, _)| h.clone()).unwrap_or_default()
}

/// How many plugins this game's load order has.
pub(super) fn plugin_count() -> u32 {
    LOAD_ORDER.get().map_or(0, |(_, p, _)| p.len() as u32)
}

/// Ordered plugin filenames compared by co-op (empty before plugins are opened; excludes
/// trailing record-less store edition files per `super::edition`).
pub(super) fn plugins() -> Vec<String> {
    LOAD_ORDER.get().map(|(_, p, _)| p.clone()).unwrap_or_default()
}

/// This game's store edition (`super::edition`; `""` for none of the store files).
pub(super) fn edition() -> String {
    LOAD_ORDER.get().map(|(_, _, e)| e.clone()).unwrap_or_default()
}

/// A host's choices from the environment: a lobby a load restarted, or a scripted run.
pub(super) fn options_from_env() -> HostOptions {
    options_from(|k| std::env::var(k).ok())
}

fn options_from(env: impl Fn(&str) -> Option<String>) -> HostOptions {
    HostOptions { public: env(PUBLIC_ENV).is_some_and(|v| v.trim() == "1"), title: env(TITLE_ENV).unwrap_or_default(), password: env(PASSWORD_ENV).unwrap_or_default() }
}

/// The scripted runs' own port for split screen's lobby opened to online players (the
/// game's own is [`DEFAULT_PORT`]; [`HOST_ENV`] is not read here, it makes a run host an
/// ordinary lobby).
pub const ONLINE_PORT_ENV: &str = "NVF_COOP_ONLINE_PORT";

/// The port split screen's lobby opens to online players on.
pub(super) fn online_port() -> u16 {
    online_port_from(|k| std::env::var(k).ok())
}

fn online_port_from(env: impl Fn(&str) -> Option<String>) -> u16 {
    env(ONLINE_PORT_ENV).and_then(|v| v.trim().parse().ok()).filter(|p| *p != 0).unwrap_or(DEFAULT_PORT)
}

/// The lobby a run before handed over, if it did: its port, and its online code with the
/// secret that takes it back.
pub(super) fn handed_over() -> Option<(u16, Option<(String, String)>)> {
    handed_over_from(|k| std::env::var(k).ok())
}

fn handed_over_from(env: impl Fn(&str) -> Option<String>) -> Option<(u16, Option<(String, String)>)> {
    let port = env(HOST_ENV)?.trim().parse().ok()?;
    let again = env(CODE_ENV).zip(env(SECRET_ENV)).filter(|(c, s)| nvf_signal::code::Code::parse(c).is_some() && !s.is_empty());
    Some((port, again))
}

/// Every variable of the lobby's environment ([`HOST_ENV`] and the rest).
const LOBBY_ENV: [&str; 7] = [HOST_ENV, CODE_ENV, SECRET_ENV, OPENED_ENV, PUBLIC_ENV, TITLE_ENV, PASSWORD_ENV];

/// The environment a host's lobby goes to the next run in: each variable, and its value
/// (None: removed). A code still being asked for (shown in brackets) is not one.
fn lobby_env(coop: &Coop) -> Vec<(&'static str, Option<String>)> {
    let o = &coop.host_options;
    vec![
        (HOST_ENV, Some(coop.port.to_string())),
        (CODE_ENV, coop.code.clone().filter(|c| !c.starts_with('('))),
        (SECRET_ENV, coop.secret.clone()),
        (OPENED_ENV, coop.opened.then(|| "1".to_string())),
        (PUBLIC_ENV, Some(if o.public { "1" } else { "0" }.to_string())),
        (TITLE_ENV, Some(o.title.clone())),
        (PASSWORD_ENV, Some(o.password.clone())),
    ]
}

/// A host's run that a load restarts hands its lobby to the new run (module notes): the
/// port, the code, the secret and the host's choices go in the environment the new run is
/// started with, and the link is let go without a goodbye, so the guests wait for it.
pub(super) fn hand_over(coop: &mut Coop) {
    if coop.link.is_none() {
        return;
    }
    info!("co-op: a load restarts the game: the lobby goes with it (port {})", coop.port);
    for (k, v) in lobby_env(coop) {
        match v {
            Some(v) => std::env::set_var(k, v),
            None => std::env::remove_var(k),
        }
    }
    let_go(coop);
}

/// The link of a host whose game starts again for a load: its guests are told the host is
/// loading a save (`Link::hand_over`, so each says why it waits, #5908), and it goes
/// without a goodbye; the lobby is this run's no longer.
pub(super) fn let_go(coop: &mut Coop) {
    if let Some(link) = coop.link.take() {
        info!("co-op: the guests are told the host is loading a save");
        link.hand_over();
    }
    coop.control = None;
    coop.handed_off = true;
}

/// The lobby's environment cleared: it ended, and a later run does not open it again.
pub(super) fn forget_lobby() {
    for k in LOBBY_ENV {
        std::env::remove_var(k);
    }
}

/// The online lobby's information for the service.
fn host_info(name: &str, o: &HostOptions, place: &str, friendly_fire: bool) -> HostInfo {
    HostInfo {
        name: name.into(),
        load_order_hash: load_order(),
        plugins: plugins(),
        listing: super::browse::listing_for(o, name, place, friendly_fire, plugin_count()),
        password: o.password.clone(),
        edition: edition(),
    }
}

/// A host's link on `port`, every network, and its control, with the host's choices.
/// `again`: the online code and secret of the lobby a load restarted (the port may still be
/// the old run's for a moment: tried for a few seconds).
pub(super) fn host_link(port: u16, name: &str, o: &HostOptions, place: &str, friendly_fire: bool, again: Option<&(String, String)>) -> Result<(Link, Control), String> {
    let tries = if again.is_some() || std::env::var_os(HOST_ENV).is_some() { 40 } else { 1 };
    let mut socks = Sockets::host(port, Scope::All);
    for _ in 1..tries {
        if socks.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        socks = Sockets::host(port, Scope::All);
    }
    let socks = socks.map_err(|e| trf("Cannot open UDP port {port} on this PC ({e}): is another game using it?", &[("port", &port), ("e", &e)]).to_string())?;
    let (mut stack, control) = Stack::host(socks, identity(), None);
    if let Some(service) = super::test_service::service() {
        match again {
            Some((code, secret)) => {
                stack.go_online_again(&service, code, secret);
                info!("co-op: the online lobby {code} again, through {service}");
            }
            None => {
                stack.go_online(&service, host_info(name, o, place, friendly_fire));
                info!("co-op: asking {service} for an online code");
            }
        }
    }
    info!("co-op: hosting on UDP port {port} (encrypted; this game's key {})", stack.identity().fingerprint());
    let admission = stack.admission();
    let link = Link::new(Session::host_on(Box::new(stack), Box::new(admission))).map_err(|e| e.to_string())?;
    link.set_join_profile(nvf_build::describe(), &plugins());
    link.set_name(name);
    Ok((link, control))
}

/// A network side for a lobby: its transport, admission and control.
pub(super) type NetworkSide = (Box<dyn nvf_coop::seam::Transport>, Box<dyn nvf_coop::seam::Admission>, Control);

/// The network's side of split screen's lobby: a stack on `port` that asks `service` for an
/// online code, its admission, and its control. [`nvf_coop::net::Session::open_network`]
/// puts it beside player 2's loopback side.
pub(super) fn network_side(service: &str, port: u16, name: &str, o: &HostOptions, place: &str, friendly_fire: bool) -> Result<NetworkSide, String> {
    let socks = Sockets::host(port, Scope::All).map_err(|e| trf("Cannot open UDP port {port} on this PC ({e}): is another game using it?", &[("port", &port), ("e", &e)]).to_string())?;
    let (mut stack, control) = Stack::host(socks, identity(), None);
    stack.go_online(service, host_info(name, o, place, friendly_fire));
    info!("co-op: asking {service} for an online code (split screen's lobby, UDP port {port}, encrypted; this game's key {})", stack.identity().fingerprint());
    let admission = stack.admission();
    Ok((Box::new(stack), Box::new(admission), control))
}

/// A guest's link to the host `at` names (an online code, an address code, or an address),
/// with the lobby's password (empty: none; the service checks it for an online code).
pub(super) fn guest_link(at: &str, name: &str, password: &str) -> Result<(Link, Control, Option<u16>), Box<nvf_coop::join_error::JoinError>> {
    use nvf_coop::join_error::{AuthOrCodeKind, JoinError};

    let my_plugins = plugins();
    if let Some(nvf_signal::code::JoinForm::Online(code)) = nvf_signal::code::JoinForm::parse(at) {
        let Some(service) = super::test_service::service() else {
            return Err(Box::new(JoinError::auth_or_code(
                AuthOrCodeKind::LanOnlyOnlineCode,
                tr("That is an online code, and Co-op connection is set to LAN only: change it in Settings to join."),
            )));
        };
        let me = identity();
        let token = stack::token_of(&me.public());
        let fp = me.fingerprint();
        let (stack, control) = Stack::join_online(&service, code, name, nvf_coop::online::GuestProfile { load_order_hash: &load_order(), plugins: &my_plugins, edition: &edition() }, password, me)
            .map_err(|e| Box::new(JoinError::unreachable(trf("Cannot open a connection: {e}", &[("e", &e)]).to_string(), None)))?;
        info!("co-op: joining online code {at} through {service} as {name} (encrypted; this game's key {fp})");
        let admission = stack.admission();
        let s = Session::join_on(Box::new(stack), Box::new(admission), &[stack::ONLINE_HOST], 0, name, token);
        let link = Link::new(s).map_err(|e| Box::new(JoinError::other(e.to_string())))?;
        link.set_join_profile(nvf_build::describe(), &my_plugins);
        return Ok((link, control, None));
    }
    let (candidates, key) = match Lobby::decode(at) {
        Some(l) => (l.candidates(reach::local_ip), l.key()),
        None if at.contains('.') || at.contains(':') => (resolve(at).into_iter().collect(), 0),
        None => (Vec::new(), 0),
    };
    if candidates.is_empty() {
        return Err(Box::new(JoinError::auth_or_code(
            AuthOrCodeKind::InvalidCode,
            tr("That is not a lobby code: check it with the host."),
        )));
    }
    let lan_port = candidates.first().map(SocketAddr::port);
    let socks = Sockets::guest(&candidates)
        .map_err(|e| Box::new(JoinError::unreachable(trf("Cannot open a connection: {e}", &[("e", &e)]).to_string(), lan_port)))?;
    let me = identity();
    let token = stack::token_of(&me.public());
    info!("co-op: joining {candidates:?} as {name} (encrypted; this game's key {})", me.fingerprint());
    let (stack, control) = Stack::guest(socks, me, key);
    let admission = stack.admission();
    let s = Session::join_on(Box::new(stack), Box::new(admission), &candidates, key, name, token);
    let link = Link::new(s).map_err(|e| Box::new(JoinError::other(e.to_string())))?;
    link.set_join_profile(nvf_build::describe(), &my_plugins);
    Ok((link, control, lan_port))
}

/// How many times a guest's run that a load started tries for the local port the run before
/// it held, a quarter of a second apart (that run lets its link go before this one starts,
/// and may hold the port a moment longer).
const OLD_PORT_TRIES: u32 = 12;

/// A guest's link straight back to the host the run before it was with (a load restarted
/// the game; `nvf_coop::stack::Resume`): from the same local port, so the routers on the
/// way still know the path, and to no host but the one that proves the same key. Without
/// that port (still held, or taken) it asks from another: enough on a network that lets the
/// host's answers in from any of this PC's ports.
pub(super) fn guest_link_again(r: &stack::Resume, name: &str) -> Result<(Link, Control), String> {
    let to = [r.host];
    let mut socks = Sockets::guest_on(&to, r.v4.unwrap_or(0), r.v6.unwrap_or(0));
    for _ in 1..OLD_PORT_TRIES {
        if socks.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        socks = Sockets::guest_on(&to, r.v4.unwrap_or(0), r.v6.unwrap_or(0));
    }
    let same_port = socks.is_ok();
    let socks = socks.or_else(|_| Sockets::guest(&to)).map_err(|e| e.to_string())?;
    let me = identity();
    let token = stack::token_of(&me.public());
    info!(
        "co-op: going straight back to the host at {} as {name} (a load restarted the game; encrypted; this game's key {}; {})",
        r.host,
        me.fingerprint(),
        if same_port { "from the local port the run before held" } else { "from another local port: the one the run before held is taken" }
    );
    let (stack, control) = Stack::guest_again(socks, me, r.host_key);
    let admission = stack.admission();
    let mut s = Session::join_on(Box::new(stack), Box::new(admission), &to, 0, name, token);
    // The network thread can receive a welcome as soon as it starts.
    s.set_join_profile(nvf_build::describe(), &plugins());
    let link = Link::new(s).map_err(|e| e.to_string())?;
    Ok((link, control))
}

/// An address typed in (a host name or IP, with or without the port).
fn resolve(at: &str) -> Option<SocketAddr> {
    let at = at.trim();
    let with_port = if at.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { at.to_string() } else { format!("{at}:{DEFAULT_PORT}") };
    let all: Vec<SocketAddr> = with_port.to_socket_addrs().ok()?.collect();
    all.iter().find(|a| a.is_ipv4()).or(all.first()).copied()
}

/// The address code: the router asked to open `port`, on a thread (it takes seconds).
pub(super) fn reach_out(port: u16) -> Mutex<Receiver<Reach>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("coop-reach".into())
        .spawn(move || {
            let _ = tx.send(reach::open(port));
        })
        .ok();
    Mutex::new(rx)
}

/// The router's port, closed again (a host that opened it leaves).
pub(super) fn close_router(port: u16) {
    std::thread::Builder::new().name("coop-reach".into()).spawn(move || reach::close(port)).ok();
}

/// The file in the game's home the lobby's code is written to, for the host to copy
/// (the host's Co-op screen says so).
const CODE_FILE: &str = "lobby-code.txt";

/// [`CODE_FILE`] removed: the lobby it named is closed.
pub(super) fn forget_code() {
    if let Some(f) = fnv_install::EngineHome::default_root().map(|h| h.join(CODE_FILE)) {
        let _ = std::fs::remove_file(f);
    }
}

/// The lobby's code, kept in [`CODE_FILE`].
fn keep_code(code: &str) {
    if let Some(f) = fnv_install::EngineHome::default_root().map(|h| h.join(CODE_FILE)) {
        if let Err(e) = std::fs::write(&f, format!("{code}
")) {
            warn!("co-op: cannot write {}: {e}", f.display());
        }
    }
}

/// The router's answer, once it came: the lobby's address code.
pub(super) fn take_reach(coop: &mut Coop) {
    let Some(r) = coop.reaching.as_ref().and_then(|rx| rx.lock().ok()?.try_recv().ok()) else { return };
    coop.reaching = None;
    let code = r.lobby.encode();
    let local = r.local.map_or_else(|| "none".into(), |ip| ip.to_string());
    info!("co-op: lobby code {code} (host {}, this network {local}, port {}; open to the internet: {})", r.lobby.host, r.lobby.port, r.opened);
    if let Some(link) = &coop.link {
        link.set_lobby(r.lobby.key());
    }
    if let Some(n) = &r.note {
        warn!("co-op: {n}");
    }
    keep_code(&code);
    coop.code = Some(code);
    coop.note = r.note;
    coop.opened = r.opened;
}

/// What the matchmaking service and its checks said (`nvf_coop::online`).
pub(super) fn online_event(coop: &mut Coop, e: OnlineEvent, notes: &mut Vec<String>) {
    match e {
        OnlineEvent::Code { code, secret } => {
            info!("co-op: lobby code {code} (online: the matchmaking service introduces players; the game's traffic goes between the games)");
            keep_code(&code);
            super::test_service::join_as_test_guest(&code, &coop.host_options.password, &load_order());
            coop.secret = Some(secret).filter(|s| !s.is_empty());
            coop.code = Some(code);
            coop.online_pending = false;
            coop.note = None;
        }
        // Split screen's lobby opened to online players, no code given yet: the reason is
        // shown, and the lobby stays local (no address code: the router is not asked for split
        // screen). A failure after the code was given (the service lost) is logged only, as
        // the ordinary host lobby does: the online guests stay.
        OnlineEvent::Failed(why) if coop.local_only() => {
            warn!("co-op: online code: {why}");
            if coop.online_pending {
                let shown = trf("No online code: {why}", &[("why", &why)]).to_string();
                notes.push(shown.clone());
                coop.close_online(Some(shown));
            }
        }
        OnlineEvent::Failed(why) if coop.is_host() => {
            warn!("co-op: online code: {why}");
            if std::mem::take(&mut coop.online_pending) {
                info!("co-op: no online code: a code of this PC's address instead");
                coop.reaching = Some(reach_out(coop.port));
            }
        }
        OnlineEvent::Failed(why) => {
            let detailed = coop.control.as_ref().and_then(Control::take_join_error);
            coop.link = None;
            coop.control = None;
            if let Some(err) = detailed {
                coop.fail_detailed(err);
            } else {
                coop.fail(&why);
            }
        }
        // In the host's game until now: the session ended, not a join that failed.
        OnlineEvent::Dropped(why) => {
            info!("co-op: the session ended: {why}");
            coop.link = None;
            coop.control = None;
            let shown = fnv_util::words::tr_str(&why).to_string();
            coop.joining = Joining::Failed(shown.clone());
            notes.push(shown);
        }
        OnlineEvent::HostAt(at) => info!("co-op: the host is at {at}: saying hello there"),
        OnlineEvent::HostVia(at) => info!("co-op: the host is reached through another player at {at} (relayed)"),
        OnlineEvent::RelayFor(peer) => info!("co-op: relaying for guest {peer}, who cannot reach the host"),
        OnlineEvent::RelayAt { peer, addr } => info!("co-op: guest {peer}, relayed, is at {addr}"),
        OnlineEvent::RelayEnd(peer) => info!("co-op: no longer relaying for guest {peer}"),
        OnlineEvent::JoinAsk { peer, name } => {
            info!("co-op: {name} asks to join (guest {peer}): the host decides in the Co-op Lobby");
            notes.push(trf("{name} wants to join: open the Co-op Lobby to let them in", &[("name", &name)]).to_string());
            coop.asking.retain(|(p, _)| *p != peer);
            coop.asking.push((peer, name));
        }
        OnlineEvent::JoinAskOver(peer) => coop.asking.retain(|(p, _)| *p != peer),
        OnlineEvent::AwaitingHost => {
            info!("co-op: waiting for the host to let this game in");
            coop.awaiting_host = true;
            coop.finding_since = None;
        }
        OnlineEvent::LetIn => {
            info!("co-op: the host let this game in");
            coop.awaiting_host = false;
            coop.finding_since = None;
        }
        OnlineEvent::HostedOpen { relay, side, .. } => info!("co-op: a session on the hosted relay {relay} ({side:?} side)"),
        OnlineEvent::Note(n) => info!("co-op: online: {n}"),
        OnlineEvent::OtherEdition { name, mine, theirs } => {
            info!("co-op: another store edition: {} {theirs:?}, this game {mine:?} (joining goes on)", name.as_deref().unwrap_or("the host"));
            notes.push(super::edition::notice(name.as_deref(), &mine, &theirs));
        }
    }
}

/// The service's events for this game, and the router's answer (once a frame).
pub(super) fn poll(mut coop: ResMut<Coop>, mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>) {
    let coop = &mut *coop;
    take_reach(coop);
    let Some(events) = coop.control.as_ref().map(Control::events) else { return };
    let mut notes = Vec::new();
    for e in events {
        online_event(coop, e, &mut notes);
        if coop.local_only() && coop.control.is_none() {
            break; // the lobby closed online: the rest of this batch is stale
        }
    }
    if let Some(c) = corner.as_mut() {
        for n in notes {
            c.push(n.into());
        }
    }
}

/// What the lobby shows for a failed join because the host said so.
pub(super) fn kicked_note(banned: bool) -> String {
    if banned {
        tr("The host removed you from the lobby and will not let you back in.").into()
    } else {
        tr("The host removed you from the lobby.").into()
    }
}

/// A guest's search gives up after `FIND_FOR`, or longer while the host is asked.
pub(super) fn waited_too_long(coop: &Coop, since: f32, now: f32) -> bool {
    let limit = if coop.awaiting_host { nvf_coop::online::ASK_FOR.as_secs_f32() + super::FIND_FOR } else { super::FIND_FOR };
    coop.joining == Joining::Finding && now - since > limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A host's lobby goes to the next run and comes back as it was: the port, the online
    /// code with its secret, the router's port, and the host's choices.
    #[test]
    fn a_lobby_goes_to_the_next_run_and_back() {
        let mut coop = Coop::new("Courier".into());
        coop.port = 27999;
        coop.code = Some("K7Q-M2X".into());
        coop.secret = Some("s3cr3t".into());
        coop.opened = true;
        coop.host_options = HostOptions { public: true, title: "Vegas run".into(), password: "pw".into() };
        let env: HashMap<&str, String> = lobby_env(&coop).into_iter().filter_map(|(k, v)| Some((k, v?))).collect();
        assert_eq!(env.len(), LOBBY_ENV.len());
        let get = |k: &str| env.get(k).cloned();
        assert_eq!(handed_over_from(get), Some((27999, Some(("K7Q-M2X".into(), "s3cr3t".into())))));
        assert_eq!(options_from(get), coop.host_options);
        // A code still being asked for, and no secret: the port alone; nothing set, none.
        coop.code = Some("(asking for a code...)".into());
        coop.secret = None;
        let env: HashMap<&str, String> = lobby_env(&coop).into_iter().filter_map(|(k, v)| Some((k, v?))).collect();
        assert!(!env.contains_key(CODE_ENV) && !env.contains_key(SECRET_ENV));
        assert_eq!(handed_over_from(|k| env.get(k).cloned()), Some((27999, None)));
        assert_eq!(handed_over_from(|_| None), None);
    }

    /// The port split screen's lobby opens to online players on: the default, or a run's own.
    #[test]
    fn the_online_port_is_the_default_unless_a_run_names_one() {
        assert_eq!(online_port_from(|_| None), DEFAULT_PORT);
        assert_eq!(online_port_from(|_| Some(" 27973 ".into())), 27973);
        assert_eq!(online_port_from(|_| Some("junk".into())), DEFAULT_PORT);
        assert_eq!(online_port_from(|_| Some("0".into())), DEFAULT_PORT);
    }

    /// A failure of the service for split screen's lobby opened to online players: before
    /// the code was given the lobby closes online again and says why (the page's note); after
    /// it, the online side stays (its guests are not kicked) and only the log says so.
    #[test]
    fn the_service_failing_closes_the_online_side_only_before_its_code() {
        let mut coop = Coop::new("Courier".into());
        coop.host_local(None).expect("a loopback lobby");
        let (_, _, control) = network_side("http://127.0.0.1:9", 0, "Courier", &HostOptions::default(), "", false).expect("a network side");
        let mut notes = Vec::new();
        coop.control = Some(control);
        coop.online_pending = false;
        coop.code = Some("K7Q-M2X".into());
        online_event(&mut coop, OnlineEvent::Failed("service lost".into()), &mut notes);
        assert!(coop.control.is_some() && coop.code.is_some() && notes.is_empty(), "after the code: the guests stay");
        coop.online_pending = true;
        coop.code = None;
        online_event(&mut coop, OnlineEvent::Failed("no service".into()), &mut notes);
        assert!(coop.control.is_none() && coop.local_only(), "before the code: closed online, player 2's lobby stays");
        assert_eq!(notes.len(), 1);
        assert_eq!(coop.note.as_deref(), notes.first().map(String::as_str));
    }

    /// The same load order hashes the same on every PC (case does not matter); another
    /// order does not.
    #[test]
    fn the_load_order_hash_follows_the_order() {
        let a = load_order_hash(&["FalloutNV.esm".into(), "DeadMoney.esm".into()]);
        assert_eq!(a, load_order_hash(&["falloutnv.esm".into(), "deadmoney.ESM".into()]));
        assert_ne!(a, load_order_hash(&["DeadMoney.esm".into(), "FalloutNV.esm".into()]));
        assert_eq!(a.len(), 16);
    }
}
