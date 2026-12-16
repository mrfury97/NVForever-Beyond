//! `nvf-relay`: a co-op relay a player hosts (#3795 section 9, option 2). The state machine and
//! wire format are `nvf_nat::hosted`; this is the sockets around it, plus OS randomness for
//! return-check cookie secrets (#3908).
//!
//! One socket per `--listen` address (an IPv4 one and an IPv6 one, say), sharing one table of
//! sessions, so a guest on IPv6 and a host on IPv4 still meet. A packet goes out on the socket
//! of the destination's family.
//!
//! What it carries is capped by `nvf_nat::hosted`: `--max-sessions` pairs, `--rate` bytes a
//! second per side, and payloads of at most `MAX_PAYLOAD` bytes; a datagram is read into a
//! 2048-byte buffer and never more. Sessions are made only after a
//! return check, so a spoofed address cannot fill them. A panic while handling one datagram
//! drops that datagram and leaves the socket's thread serving, and the shared table's lock is
//! taken back from a poisoned state ([`lock`]), so one panic cannot stop the relay (#7910).

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

pub use nvf_nat::hosted::{ServerConfig, Stats};
use nvf_nat::hosted::Server;

/// How often a status line is printed.
pub const STATUS_EVERY: Duration = Duration::from_secs(60);

/// A running relay: its sockets' addresses, and a switch to stop it.
pub struct Relay {
    pub addrs: Vec<SocketAddr>,
    stop: Arc<AtomicBool>,
    server: Arc<Mutex<Server>>,
    threads: Vec<thread::JoinHandle<()>>,
}

/// A mutex's guard whether or not another thread panicked holding it: the session table is
/// still served rather than every later caller panicking on the poison (#7910).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A 256-bit secret from the operating system's random source, for return-check cookies (#3908).
pub fn os_secret() -> [u8; 32] {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("the operating system's random source");
    b
}

impl Relay {
    /// Binds every address and starts one thread per socket.
    pub fn start(listen: &[SocketAddr], mut cfg: ServerConfig) -> io::Result<Relay> {
        if cfg.random_secret.is_none() {
            cfg.random_secret = Some(os_secret);
        }
        let mut sockets = Vec::new();
        for a in listen {
            let s = UdpSocket::bind(a)?;
            s.set_read_timeout(Some(Duration::from_millis(250)))?;
            sockets.push(s);
        }
        let addrs = sockets.iter().map(UdpSocket::local_addr).collect::<io::Result<Vec<_>>>()?;
        let sockets = Arc::new(sockets);
        let server = Arc::new(Mutex::new(Server::new(cfg)));
        let stop = Arc::new(AtomicBool::new(false));
        let threads = (0..sockets.len())
            .map(|i| {
                let (sockets, server, stop) = (sockets.clone(), server.clone(), stop.clone());
                thread::Builder::new().name(format!("nvf-relay-{i}")).spawn(move || serve(i, &sockets, &server, &stop))
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Relay { addrs, stop, server, threads })
    }

    pub fn stats(&self) -> Stats {
        lock(&self.server).stats()
    }

    pub fn sessions(&self) -> usize {
        lock(&self.server).sessions()
    }

    /// Lets go of silent sides. The binary calls this each second.
    pub fn expire(&self) {
        lock(&self.server).expire(Instant::now());
    }

    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let _ = t.join();
        }
    }
}

fn serve(me: usize, sockets: &[UdpSocket], server: &Mutex<Server>, stop: &AtomicBool) {
    let mut buf = [0u8; 2048];
    while !stop.load(Ordering::Relaxed) {
        let (n, from) = match sockets[me].recv_from(&mut buf) {
            Ok(r) => r,
            // Timeouts, and on Windows the ICMP "port unreachable" a send earlier caused.
            Err(_) => continue,
        };
        let out = match panic::catch_unwind(AssertUnwindSafe(|| lock(server).on_datagram(from, &buf[..n], Instant::now()))) {
            Ok(out) => out,
            Err(_) => {
                eprintln!("nvf-relay: handling a datagram panicked; dropped it, serving on");
                continue;
            }
        };
        for (to, bytes) in out {
            let sock = sockets.iter().find(|s| s.local_addr().is_ok_and(|l| l.is_ipv4() == to.is_ipv4())).unwrap_or(&sockets[me]);
            let _ = sock.send_to(&bytes, to);
        }
    }
}

/// The command line: `--listen ADDR` (repeatable, default `0.0.0.0:47961`), `--max-sessions N`,
/// `--rate BYTES_PER_SECOND`. Returns the addresses and limits, or a message for the user.
pub fn parse_args(args: &[String]) -> Result<(Vec<SocketAddr>, ServerConfig), String> {
    let mut listen = Vec::new();
    let mut cfg = ServerConfig::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--listen" => {
                let v = value("--listen")?;
                listen.push(v.parse().map_err(|_| format!("--listen {v}: not an address such as 0.0.0.0:47961 or [::]:47961"))?);
            }
            "--max-sessions" => {
                let v = value("--max-sessions")?;
                cfg.max_sessions = v.parse().map_err(|_| format!("--max-sessions {v}: not a number"))?;
            }
            "--rate" => {
                let v = value("--rate")?;
                cfg.rate = v.parse().map_err(|_| format!("--rate {v}: not a number of bytes a second"))?;
            }
            "-h" | "--help" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    if listen.is_empty() {
        listen.push(SocketAddr::from(([0, 0, 0, 0], 47961)));
    }
    Ok((listen, cfg))
}

pub const USAGE: &str = "nvf-relay: a co-op relay for friends whose networks cannot reach each other.

Players put this machine's public address in their game's [Coop] Relay=host:port setting.
Game traffic stays end-to-end encrypted: the relay cannot read or change it.

  --listen ADDR          a UDP address to listen on (repeatable; default 0.0.0.0:47961,
                         add [::]:47961 for IPv6)
  --max-sessions N       pairs of players held at once (default 256)
  --rate BYTES           bytes a second each player may send (default 262144)

Open the UDP port on your firewall and router. The relay keeps nothing on disk.";

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    /// #7910: a thread that panicked holding the session table's lock leaves it poisoned; the
    /// relay still answers datagrams and its status calls.
    #[test]
    fn a_poisoned_lock_leaves_the_relay_serving() {
        use nvf_nat::hosted::{session_id, Client, Received, Side};
        let relay = Relay::start(&["127.0.0.1:0".parse().unwrap()], ServerConfig::default()).unwrap();
        let server = relay.server.clone();
        let _ = thread::spawn(move || {
            let _held = server.lock();
            panic!("a handler panicked on purpose");
        })
        .join();
        assert!(relay.server.is_poisoned());
        relay.expire();
        assert_eq!(relay.sessions(), 0);
        let at = relay.addrs[0];
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut client = Client::new(at, session_id(&[1; 32], &[2; 32]), Side::Host);
        let now = Instant::now();
        let mut buf = [0u8; 2048];
        for _ in 0..2 {
            sock.send_to(&client.poll(now).unwrap(), at).unwrap();
            let (n, _) = sock.recv_from(&mut buf).expect("an answer from the relay");
            assert_eq!(client.on_datagram(&buf[..n]), Received::Control);
        }
        assert!(client.bound());
        assert_eq!(relay.sessions(), 1);
        relay.stop();
    }

    #[test]
    fn parses() {
        let (l, c) = parse_args(&[]).unwrap();
        assert_eq!(l, vec![SocketAddr::from(([0, 0, 0, 0], 47961))]);
        assert_eq!(c.max_sessions, 256);
        let (l, c) = parse_args(&args("--listen 127.0.0.1:5000 --listen [::1]:5000 --max-sessions 4 --rate 1000")).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!((c.max_sessions, c.rate), (4, 1000));
        assert!(parse_args(&args("--listen nope")).is_err());
        assert!(parse_args(&args("--rate")).is_err());
        assert!(parse_args(&args("--bogus")).is_err());
    }
}
