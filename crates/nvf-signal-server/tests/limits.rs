//! The server's caps on real sockets (#7910): connections in all and per address, lobbies,
//! sockets on one lobby and the WebSocket message size. Each is refused with the wire's JSON
//! 429 `rate_limited` (or the socket closes), and the server serves on once room frees.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use nvf_signal::standin::Config;
use nvf_signal_server::{deployment_config, parse_args, Limits, Server};
use tungstenite::{connect, Message};

/// The whole answer to one request: (status, head, body).
fn http(addr: SocketAddr, method: &str, path: &str, body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\nhost: x\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
    answer(s)
}

fn answer(mut s: TcpStream) -> (u16, String, String) {
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out[9..12].parse().unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap();
    (status, head.to_lowercase(), body.to_string())
}

fn error_of(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body).unwrap()["error"].as_str().unwrap_or_default().to_string()
}

fn create_body() -> String {
    let key = "01".repeat(32);
    serde_json::json!({"wire":1,"protocol":138,"build":"0.8.1","load_order_hash":"abc","max_players":3,"host_key":key,"name":"Courier"}).to_string()
}

fn start(cfg: Config, limits: Limits) -> Server {
    Server::start_with("127.0.0.1:0".parse().unwrap(), cfg, limits).unwrap()
}

/// Waits until the server counts `want` connections.
fn connections_settle(server: &Server, want: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.connections() != want {
        assert!(Instant::now() < deadline, "{} connections, want {want}", server.connections());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn refused_then_room(limits: Limits) {
    let server = start(deployment_config(0, Vec::new()), limits);
    // Two connections that send nothing hold their slots.
    let held: Vec<TcpStream> = (0..2).map(|_| TcpStream::connect(server.addr).unwrap()).collect();
    connections_settle(&server, 2);
    let (status, head, body) = answer(TcpStream::connect(server.addr).unwrap());
    assert_eq!((status, error_of(&body).as_str()), (429, "rate_limited"), "{body}");
    assert!(head.contains("retry-after:"), "{head}");
    // One goes: its slot is free again.
    drop(held);
    connections_settle(&server, 0);
    assert_eq!(http(server.addr, "GET", "/nope", "").0, 404);
}

#[test]
#[cfg_attr(windows, ignore = "opens a TCP listener on Windows")]
fn connections_past_the_total_cap_are_refused() {
    refused_then_room(Limits { max_connections: 2, max_per_address: 0, ..Limits::default() });
}

#[test]
#[cfg_attr(windows, ignore = "opens a TCP listener on Windows")]
fn connections_past_the_per_address_cap_are_refused() {
    refused_then_room(Limits { max_connections: 0, max_per_address: 2, ..Limits::default() });
}

#[test]
#[cfg_attr(windows, ignore = "opens a TCP listener on Windows")]
fn lobbies_past_the_cap_get_a_429() {
    let server = start(Config { max_lobbies: 1, ..deployment_config(0, Vec::new()) }, Limits::default());
    assert_eq!(http(server.addr, "POST", "/v1/lobbies", &create_body()).0, 200);
    let (status, head, body) = http(server.addr, "POST", "/v1/lobbies", &create_body());
    assert_eq!((status, error_of(&body).as_str()), (429, "rate_limited"), "{body}");
    assert!(head.contains("retry-after:"), "{head}");
    assert_eq!(server.lobbies(), 1);
}

#[test]
#[cfg_attr(windows, ignore = "opens a TCP listener on Windows")]
fn sockets_past_the_lobby_cap_get_a_429() {
    let server = start(Config { max_sockets_per_lobby: 1, ..deployment_config(0, Vec::new()) }, Limits::default());
    let (_, _, body) = http(server.addr, "POST", "/v1/lobbies", &create_body());
    let code = serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"].as_str().unwrap().to_string();
    let url = format!("ws://{}/v1/lobbies/{code}/ws", server.addr);
    let first = connect(&url).unwrap();
    match connect(&url) {
        Err(tungstenite::Error::Http(r)) => assert_eq!(r.status().as_u16(), 429),
        other => panic!("a second socket on a one-socket lobby: {:?}", other.map(|_| ())),
    }
    // The first one closing frees the slot.
    drop(first);
    let deadline = Instant::now() + Duration::from_secs(10);
    while connect(&url).is_err() {
        assert!(Instant::now() < deadline, "the slot never freed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg_attr(windows, ignore = "opens a TCP listener on Windows")]
fn a_message_past_the_cap_closes_its_socket() {
    let server = start(deployment_config(0, Vec::new()), Limits { max_message: 1024, ..Limits::default() });
    let (_, _, body) = http(server.addr, "POST", "/v1/lobbies", &create_body());
    let code = serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"].as_str().unwrap().to_string();
    let (mut ws, _) = connect(format!("ws://{}/v1/lobbies/{code}/ws", server.addr)).unwrap();
    ws.send(Message::text("x".repeat(4096))).unwrap();
    // The server closes the socket instead of answering.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => panic!("an answer to an oversized message: {t}"),
            Ok(_) => {}
            Err(_) => break,
        }
        assert!(Instant::now() < deadline);
    }
    connections_settle(&server, 0);
    assert_eq!(http(server.addr, "GET", &format!("/v1/lobbies/{code}"), "").0, 200);
}

#[test]
fn the_caps_on_the_command_line() {
    let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
    let (_, cfg, limits) = parse_args(&[]).unwrap();
    assert_eq!(limits, Limits::default());
    assert_eq!((cfg.max_lobbies, cfg.max_sockets_per_lobby), (Config::default().max_lobbies, Config::default().max_sockets_per_lobby));
    let (_, cfg, limits) = parse_args(&args(
        "--max-connections 10 --max-per-address 0 --max-queue 8 --max-message 2048 --max-lobbies 3 --max-lobby-sockets 7",
    ))
    .unwrap();
    assert_eq!((limits.max_connections, limits.max_per_address, limits.max_queue, limits.max_message), (10, 0, 8, 2048));
    assert_eq!((cfg.max_lobbies, cfg.max_sockets_per_lobby), (3, 7));
    assert!(cfg.random.is_some(), "still a deployment config");
    assert!(parse_args(&args("--max-queue lots")).is_err());
    assert!(parse_args(&args("--max-lobbies")).is_err());
}
