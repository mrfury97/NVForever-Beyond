//! `nvf-signal-server`: co-op matchmaking anyone can run (#3795 section 6, "Self-hosting", and
//! section 12's offline tests). It is `nvf_signal::standin::StandIn`, the same rules the
//! Cloudflare Worker follows (`docs/design/coop-signal-wire.md`), behind one TCP port:
//!
//! - `POST /v1/lobbies`, `GET /v1/lobbies/{code}`, and the lobby browser's `GET /v1/browse` and
//!   `POST /v1/lobbies/{code}/report`: plain HTTP/1.1, one request a connection.
//! - `GET /v1/lobbies/{code}/ws`: the lobby WebSocket (`ws://`).
//!
//! No TLS: on loopback or a LAN the game takes `NVF_COOP_SIGNAL=http://host:port`; on the
//! internet, put a TLS proxy in front. No rate limit, no logs of addresses, nothing on disk.
//! One thread per connection, which is plenty for a handful of lobbies.
//!
//! What it holds is capped (#7910, [`Limits`]): connections in all and from one address,
//! frames queued for one socket, the size of a WebSocket message, and (in the stand-in) lobbies
//! and sockets on one lobby. Work past a cap is refused or dropped with a line on stderr
//! saying which cap. A panic in one connection's thread ends that connection only: every lock
//! is taken back from a poisoned state ([`lock`]), and the accept loop survives a panic in the
//! lobby clock.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nvf_signal::standin::{rate_limited, Config, ConnId, Out, StandIn};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

/// The largest request head read (request line and headers).
const MAX_HEAD: usize = 8 * 1024;
/// The largest request body read (a create call is a few hundred bytes).
const MAX_BODY: usize = 16 * 1024;

/// What the server lets one machine, and everyone together, hold (#7910). 0 in a count means
/// no cap there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Connections open at once, HTTP and WebSocket together (512).
    pub max_connections: usize,
    /// Connections open at once from one address (64). Behind a proxy every connection comes
    /// from the proxy's address: raise it, or set 0, and let the proxy limit per client.
    pub max_per_address: usize,
    /// Frames waiting to go out on one socket (256). A socket whose peer stops reading is
    /// closed when its queue fills, instead of growing it.
    pub max_queue: usize,
    /// The largest WebSocket message or frame taken (64 KiB; the wire's largest message, a
    /// join with its candidates, is well under 2 KiB).
    pub max_message: usize,
    /// How long one write may block on a peer that does not read (10 s); the socket closes
    /// after it.
    pub write_timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_connections: 512, max_per_address: 64, max_queue: 256, max_message: 64 * 1024, write_timeout: Duration::from_secs(10) }
    }
}

/// A mutex's guard whether or not another thread panicked holding it. Each holder leaves the
/// stand-in and the socket table whole between calls, so the state is still served rather
/// than every later caller panicking on the poison (#7910).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A random u64 from the operating system, for codes and secrets.
pub fn os_random() -> u64 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("the operating system's random source");
    u64::from_le_bytes(b)
}

/// A config for a real deployment: codes and secrets from [`os_random`].
pub fn deployment_config(min_protocol: u32, stun: Vec<String>) -> Config {
    Config { min_protocol, stun, random: Some(os_random), ..Config::default() }
}

struct Shared {
    standin: Mutex<StandIn>,
    sockets: Mutex<HashMap<ConnId, SyncSender<(String, bool)>>>,
    /// Connections open from each address; their sum is the total.
    open: Mutex<HashMap<IpAddr, usize>>,
    limits: Limits,
    stop: AtomicBool,
}

impl Shared {
    /// Queues each frame for its socket. A socket whose queue is full has stopped reading: its
    /// sender is dropped, which closes it, rather than letting the queue grow.
    fn dispatch(&self, outs: Vec<Out>) {
        let mut socks = lock(&self.sockets);
        for o in outs {
            let Some(tx) = socks.get(&o.conn) else { continue };
            match tx.try_send((o.text, o.close)) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                Err(TrySendError::Full(_)) => {
                    eprintln!("nvf-signal-server: a socket's queue is full ({} frames), closing it", self.limits.max_queue);
                    socks.remove(&o.conn);
                }
            }
        }
    }

    /// Counts a new connection from `ip`, or says which cap refuses it.
    fn admit(self: &Arc<Self>, ip: IpAddr) -> Result<Admitted, &'static str> {
        let mut open = lock(&self.open);
        let total: usize = open.values().sum();
        if self.limits.max_connections != 0 && total >= self.limits.max_connections {
            return Err("the server's connection cap");
        }
        let mine = open.entry(ip).or_insert(0);
        if self.limits.max_per_address != 0 && *mine >= self.limits.max_per_address {
            return Err("the per-address connection cap");
        }
        *mine += 1;
        Ok(Admitted { shared: self.clone(), ip })
    }

    /// The lobby clock, kept from taking the accept loop down with it.
    fn tick(&self) {
        let ticked = panic::catch_unwind(AssertUnwindSafe(|| lock(&self.standin).tick(Instant::now())));
        match ticked {
            Ok(outs) => self.dispatch(outs),
            Err(_) => eprintln!("nvf-signal-server: the lobby clock panicked; serving on"),
        }
    }
}

/// One counted connection; dropping it (also while a panic unwinds) uncounts it.
struct Admitted {
    shared: Arc<Shared>,
    ip: IpAddr,
}

impl Drop for Admitted {
    fn drop(&mut self) {
        let mut open = lock(&self.shared.open);
        if let Some(n) = open.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.ip);
            }
        }
    }
}

/// Answers a refused connection with the wire's JSON 429 and closes it, without reading it.
/// The write is short and bounded, so the accept loop is not held up.
fn refuse(stream: TcpStream, why: &str) {
    eprintln!("nvf-signal-server: refused a connection: {why}");
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
    let _ = respond_with(stream, 429, &rate_limited("too many connections; try again shortly"), Some(5));
}

/// A running server.
pub struct Server {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
}

impl Server {
    /// Listens on `listen` and serves until [`Server::stop`], with the default [`Limits`].
    pub fn start(listen: SocketAddr, cfg: Config) -> io::Result<Server> {
        Server::start_with(listen, cfg, Limits::default())
    }

    /// Listens on `listen` and serves until [`Server::stop`].
    pub fn start_with(listen: SocketAddr, cfg: Config, limits: Limits) -> io::Result<Server> {
        let listener = TcpListener::bind(listen)?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            standin: Mutex::new(StandIn::new(cfg)),
            sockets: Mutex::new(HashMap::new()),
            open: Mutex::new(HashMap::new()),
            limits,
            stop: AtomicBool::new(false),
        });
        let s = shared.clone();
        thread::Builder::new().name("nvf-signal-accept".into()).spawn(move || {
            let mut last_tick = Instant::now();
            while !s.stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, peer)) => accept(stream, peer, &s),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
                    Err(_) => thread::sleep(Duration::from_millis(20)),
                }
                if last_tick.elapsed() >= Duration::from_secs(1) {
                    last_tick = Instant::now();
                    s.tick();
                }
            }
        })?;
        Ok(Server { addr, shared })
    }

    /// Lobbies alive.
    pub fn lobbies(&self) -> usize {
        lock(&self.shared.standin).lobbies()
    }

    /// Connections open, HTTP and WebSocket together.
    pub fn connections(&self) -> usize {
        lock(&self.shared.open).values().sum()
    }

    /// Stops accepting; open sockets end on their next read.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A new connection: counted and handed to a thread of its own, or refused with the reason
/// logged. A thread the system will not start is a refusal too, not a panic.
fn accept(stream: TcpStream, peer: SocketAddr, s: &Arc<Shared>) {
    let admitted = match s.admit(peer.ip()) {
        Ok(a) => a,
        Err(why) => return refuse(stream, why),
    };
    let s2 = s.clone();
    let mut spare = stream.try_clone().ok();
    let started = thread::Builder::new().name("nvf-signal-conn".into()).spawn(move || {
        let _admitted = admitted;
        match panic::catch_unwind(AssertUnwindSafe(|| handle(stream, &s2))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("nvf-signal-server: a request failed: {e}"),
            Err(_) => eprintln!("nvf-signal-server: a connection's handler panicked; that connection ends, the server serves on"),
        }
    });
    match started {
        // The stream's clone only closes the socket with the thread; drop it here.
        Ok(_) => drop(spare.take()),
        Err(e) => {
            // The closure (and its stream and count) went with the failed spawn.
            if let Some(stream) = spare.take() {
                refuse(stream, &format!("no thread for it ({e})"));
            }
        }
    }
}

/// The request line and headers, peeked (not consumed) so a WebSocket upgrade can still read
/// them. Returns (method, path, head length, content length).
fn peek_head(stream: &TcpStream) -> io::Result<(String, String, usize, usize)> {
    let mut buf = vec![0u8; MAX_HEAD];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let n = stream.peek(&mut buf)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if let Some(end) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).into_owned();
            let mut lines = head.split("\r\n");
            let mut first = lines.next().unwrap_or("").split(' ');
            let method = first.next().unwrap_or("").to_string();
            let path = first.next().unwrap_or("").to_string();
            let length = lines
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.trim().parse().ok())
                .unwrap_or(0);
            return Ok((method, path, end + 4, length));
        }
        if n == MAX_HEAD || Instant::now() >= deadline {
            return Err(io::ErrorKind::InvalidData.into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        _ => "Error",
    }
}

fn respond(stream: TcpStream, status: u16, body: &str) -> io::Result<()> {
    // A 429 from the stand-in's caps: try again shortly (the wire's 429 always carries one).
    respond_with(stream, status, body, (status == 429).then_some(5))
}

fn respond_with(mut stream: TcpStream, status: u16, body: &str, retry_after: Option<u32>) -> io::Result<()> {
    let retry = retry_after.map(|s| format!("retry-after: {s}\r\n")).unwrap_or_default();
    let head = format!(
        "HTTP/1.1 {status} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{retry}connection: close\r\n\r\n",
        reason(status),
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn not_found() -> String {
    r#"{"error":"not_found","message":"no such endpoint"}"#.to_string()
}

fn handle(mut stream: TcpStream, s: &Shared) -> io::Result<()> {
    // Accepted from a non-blocking listener, the stream is non-blocking too on some systems.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(s.limits.write_timeout))?;
    let (method, path, head_len, length) = peek_head(&stream)?;
    let (path, query) = path.split_once('?').map(|(p, q)| (p.to_string(), q.to_string())).unwrap_or((path, String::new()));
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    // The lobby browser (wire 2).
    if method == "GET" && parts == ["v1", "browse"] {
        let mut buf = vec![0u8; head_len];
        stream.read_exact(&mut buf)?;
        let (status, out) = lock(&s.standin).browse(&query, Instant::now());
        return respond(stream, status, &out);
    }
    #[cfg(test)]
    if parts == ["test", "panic"] {
        // A handler that panics holding the stand-in's lock (the panic test below).
        let _held = lock(&s.standin);
        panic!("a handler panicked on purpose");
    }
    if parts.len() < 2 || parts[0] != "v1" || parts[1] != "lobbies" {
        // Read what was sent first: closing on unread bytes resets the connection.
        let mut buf = vec![0u8; head_len];
        let _ = stream.read_exact(&mut buf);
        return respond(stream, 404, &not_found());
    }
    match (method.as_str(), parts.len()) {
        ("POST", 2) => {
            if length > MAX_BODY {
                return respond(stream, 413, r#"{"error":"bad_request","message":"too large"}"#);
            }
            let mut buf = vec![0u8; head_len + length];
            stream.read_exact(&mut buf)?;
            let body = String::from_utf8_lossy(&buf[head_len..]).into_owned();
            let unix = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let (status, out) = lock(&s.standin).create(&body, Instant::now(), unix);
            respond(stream, status, &out)
        }
        ("GET", 3) => {
            let mut buf = vec![0u8; head_len];
            stream.read_exact(&mut buf)?;
            let (status, out) = lock(&s.standin).info(parts[2]);
            respond(stream, status, &out)
        }
        ("POST", 4) if parts[3] == "report" => {
            if length > MAX_BODY {
                return respond(stream, 413, r#"{"error":"bad_request","message":"too large"}"#);
            }
            let mut buf = vec![0u8; head_len + length];
            stream.read_exact(&mut buf)?;
            let body = String::from_utf8_lossy(&buf[head_len..]).into_owned();
            let reporter = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
            let (status, out) = lock(&s.standin).report(parts[2], &reporter, &body);
            respond(stream, status, &out)
        }
        ("GET", 4) if parts[3] == "ws" => {
            let opened = lock(&s.standin).open(parts[2]);
            match opened {
                Err((status, body)) => {
                    let mut buf = vec![0u8; head_len];
                    stream.read_exact(&mut buf)?;
                    respond(stream, status, &body)
                }
                Ok(conn) => socket(stream, conn, s),
            }
        }
        _ => {
            let mut buf = vec![0u8; head_len];
            let _ = stream.read_exact(&mut buf);
            respond(stream, 404, &not_found())
        }
    }
}

/// One lobby socket: frames in go to the stand-in, what it sends this socket goes out.
fn socket(stream: TcpStream, conn: ConnId, s: &Shared) -> io::Result<()> {
    /// Takes the socket out of the table and the stand-in however its thread ends, a panic
    /// included, so a dead socket never holds a lobby slot.
    struct Registered<'a>(&'a Shared, ConnId);
    impl Drop for Registered<'_> {
        fn drop(&mut self) {
            lock(&self.0.sockets).remove(&self.1);
            let outs = lock(&self.0.standin).close(self.1, Instant::now());
            self.0.dispatch(outs);
        }
    }
    let (tx, rx) = mpsc::sync_channel(s.limits.max_queue.max(1));
    lock(&s.sockets).insert(conn, tx);
    let _registered = Registered(s, conn);
    let max = (s.limits.max_message != 0).then_some(s.limits.max_message);
    let config = WebSocketConfig::default().max_message_size(max).max_frame_size(max);
    let mut ws: WebSocket<TcpStream> = tungstenite::accept_with_config(stream, Some(config)).map_err(|e| io::Error::other(e.to_string()))?;
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(20)))?;
    loop {
        if s.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        loop {
            match rx.try_recv() {
                Ok((text, close)) => {
                    // A peer that stops reading fails this within the write timeout.
                    if let Err(e) = ws.send(Message::text(text)) {
                        return Err(io::Error::other(format!("a socket write failed, closing it: {e}")));
                    }
                    if close {
                        let _ = ws.close(None);
                        let _ = ws.flush();
                        return Ok(());
                    }
                }
                Err(TryRecvError::Empty) => break,
                // `dispatch` dropped the sender: the queue filled (logged there).
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                let outs = lock(&s.standin).message(conn, t.as_str(), Instant::now());
                s.dispatch(outs);
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(tungstenite::Error::Capacity(e)) => {
                return Err(io::Error::other(format!("a socket sent past the message cap ({} bytes), closing it: {e}", s.limits.max_message)))
            }
            Err(_) => return Ok(()),
        }
    }
}

/// The command line: `--listen ADDR` (default `127.0.0.1:8787`), `--stun HOST:PORT` (repeat;
/// default Cloudflare's and Google's), `--min-protocol N`, and the caps (see [`USAGE`]).
pub fn parse_args(args: &[String]) -> Result<(SocketAddr, Config, Limits), String> {
    let mut listen: SocketAddr = SocketAddr::from(([127, 0, 0, 1], 8787));
    let mut stun = Vec::new();
    let mut min_protocol = 0;
    let mut limits = Limits::default();
    let defaults = Config::default();
    let (mut max_lobbies, mut max_sockets_per_lobby) = (defaults.max_lobbies, defaults.max_sockets_per_lobby);
    fn count(name: &str, v: &str) -> Result<usize, String> {
        v.parse().map_err(|_| format!("{name} {v}: not a number"))
    }
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--listen" => {
                let v = value("--listen")?;
                listen = v.parse().map_err(|_| format!("--listen {v}: not an address such as 0.0.0.0:8787"))?;
            }
            "--stun" => stun.push(value("--stun")?),
            "--min-protocol" => {
                let v = value("--min-protocol")?;
                min_protocol = v.parse().map_err(|_| format!("--min-protocol {v}: not a number"))?;
            }
            "--max-connections" => limits.max_connections = count("--max-connections", &value("--max-connections")?)?,
            "--max-per-address" => limits.max_per_address = count("--max-per-address", &value("--max-per-address")?)?,
            "--max-queue" => limits.max_queue = count("--max-queue", &value("--max-queue")?)?,
            "--max-message" => limits.max_message = count("--max-message", &value("--max-message")?)?,
            "--max-lobbies" => max_lobbies = count("--max-lobbies", &value("--max-lobbies")?)?,
            "--max-lobby-sockets" => max_sockets_per_lobby = count("--max-lobby-sockets", &value("--max-lobby-sockets")?)?,
            "-h" | "--help" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    if stun.is_empty() {
        stun = Config::default().stun;
    }
    let cfg = Config { max_lobbies, max_sockets_per_lobby, ..deployment_config(min_protocol, stun) };
    Ok((listen, cfg, limits))
}

pub const USAGE: &str = "nvf-signal-server: co-op matchmaking anyone can run, in place of coop.nv-forever.com.

Players set NVF_COOP_SIGNAL=http://this-machine:port (or [Coop] SignalUrl). It only introduces
players: game traffic goes between the games. No TLS: for the internet, put a TLS proxy in front.

  --listen ADDR          TCP address to serve on (default 127.0.0.1:8787; 0.0.0.0:8787 for a LAN)
  --stun HOST:PORT       a STUN server handed to hosts (repeatable; default Cloudflare's and Google's)
  --min-protocol N       the oldest game protocol let in (default: any)

Caps (0 turns one off); past one, a request gets a 429 or a socket closes, with a line on stderr:
  --max-connections N    connections open at once (default 512)
  --max-per-address N    connections open at once from one address (default 64; behind a proxy
                         every connection comes from the proxy, so raise it or set 0)
  --max-lobbies N        lobbies held at once (default 1024)
  --max-lobby-sockets N  sockets open on one lobby (default 16)
  --max-queue N          frames waiting for one socket before it is closed (default 256)
  --max-message BYTES    the largest WebSocket message taken (default 65536)";

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(limits: Limits) -> Arc<Shared> {
        Arc::new(Shared {
            standin: Mutex::new(StandIn::new(Config::default())),
            sockets: Mutex::new(HashMap::new()),
            open: Mutex::new(HashMap::new()),
            limits,
            stop: AtomicBool::new(false),
        })
    }

    /// #7910: a socket whose queue is full (its peer stopped reading) is dropped from the
    /// table, which closes it, instead of its queue growing.
    #[test]
    fn a_full_queue_closes_its_socket() {
        let s = shared(Limits { max_queue: 2, ..Limits::default() });
        let (tx, rx) = mpsc::sync_channel(s.limits.max_queue);
        lock(&s.sockets).insert(7, tx);
        let out = |n: usize| (0..n).map(|i| Out { conn: 7, text: format!("{i}"), close: false }).collect::<Vec<_>>();
        s.dispatch(out(2));
        assert!(lock(&s.sockets).contains_key(&7), "within the cap");
        s.dispatch(out(1));
        assert!(!lock(&s.sockets).contains_key(&7), "past the cap");
        // What was queued still drains, then the socket sees its sender gone.
        assert_eq!(rx.try_recv().unwrap().0, "0");
        assert_eq!(rx.try_recv().unwrap().0, "1");
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
    }

    /// #7910: the connection count goes back down whichever way a connection ends.
    #[test]
    fn admitted_connections_are_uncounted() {
        let s = shared(Limits { max_connections: 3, max_per_address: 2, ..Limits::default() });
        let (a, b): (IpAddr, IpAddr) = ("192.0.2.1".parse().unwrap(), "192.0.2.2".parse().unwrap());
        let a1 = s.admit(a).unwrap();
        let _a2 = s.admit(a).unwrap();
        assert_eq!(s.admit(a).err(), Some("the per-address connection cap"));
        let _b1 = s.admit(b).unwrap();
        assert_eq!(s.admit(b).err(), Some("the server's connection cap"));
        drop(a1);
        let _b2 = s.admit(b).unwrap();
        // A panic while one is held still uncounts it.
        let s2 = s.clone();
        let _ = thread::spawn(move || {
            let _held = s2.admit("192.0.2.3".parse().unwrap());
            panic!("a handler panicked on purpose");
        })
        .join();
        assert_eq!(lock(&s.open).values().sum::<usize>(), 3);
    }

    /// #7910: a handler that panics holding the stand-in's lock ends its own connection; the
    /// server goes on serving, the poisoned lock recovered.
    #[test]
    #[cfg_attr(windows, ignore = "opens a TCP listener on Windows")]
    fn a_panicking_handler_leaves_the_server_serving() {
        let server = Server::start("127.0.0.1:0".parse().unwrap(), deployment_config(0, Vec::new())).unwrap();
        let request = |method: &str, path: &str, body: &str| {
            let mut s = TcpStream::connect(server.addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(s, "{method} {path} HTTP/1.1\r\nhost: x\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out);
            String::from_utf8_lossy(&out).into_owned()
        };
        assert_eq!(request("GET", "/test/panic", ""), "", "the panicking request gets no answer");
        assert!(server.shared.standin.is_poisoned());
        let key = "01".repeat(32);
        let create = format!(r#"{{"wire":1,"protocol":138,"build":"0.8.1","load_order_hash":"abc","max_players":3,"host_key":"{key}","name":"Courier"}}"#);
        assert!(request("POST", "/v1/lobbies", &create).starts_with("HTTP/1.1 200"));
        assert!(request("GET", "/nope", "").starts_with("HTTP/1.1 404"));
        assert_eq!(server.lobbies(), 1);
        // The panicked connection was uncounted too.
        let deadline = Instant::now() + Duration::from_secs(5);
        while server.connections() != 0 {
            assert!(Instant::now() < deadline, "{} connections left", server.connections());
            thread::sleep(Duration::from_millis(10));
        }
    }
}
