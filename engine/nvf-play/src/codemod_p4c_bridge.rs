//! Code Mods API 0.4 — Cut 4B Pillar 5 (`external-bridge`) live non-blocking worker & plugin.
//!
//! Strictly OFF BY DEFAULT: every network operation is denied until the player explicitly
//! approves the mod's exact `[network].allow_hosts` set in Settings -> Code Mods.
//!
//! - Non-blocking HTTP/1.1 client on bounded background threads (no automatic 3xx redirects,
//!   validated resolved `SocketAddr` connect, strict connect/read timeouts & payload caps).
//! - Non-blocking RFC 6455 WebSocket client on bounded background threads with bounded
//!   outbound channel and immediate socket shutdown on `ws_close`, `ReleaseHandles`, or
//!   `RetireOwner(mod_id, owner_gen)`.
//! - Loopback-only UDP `telemetry_broadcast` with per-mod rate & byte caps.

use bevy::prelude::*;
use fnv_codemod::validate_allow_host_entry;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken, OwnedResource};
use fnv_codemod::phase4b::{EventV04, NetWsPayload};
use fnv_codemod::phase4c_bridge::{
    is_loopback_ip, parse_ws_url, validate_http_request, validate_resolved_ip, validate_telemetry,
    validate_ws_message, HttpRequestSpec, ParsedEndpoint, Phase4cBridgeHost, WsMessage,
    DEFAULT_HTTP_TIMEOUT_MS, MAX_HTTP_RESPONSE_BODY_BYTES, MAX_HTTP_TIMEOUT_MS,
    MAX_INFLIGHT_HTTP_PER_MOD, MAX_OPEN_WS_PER_MOD, MAX_TELEMETRY_PER_SEC_PER_MOD,
    MAX_WS_MESSAGE_BYTES, MAX_WS_OUTBOUND_QUEUE, MIN_HTTP_TIMEOUT_MS,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct ModNetworkPolicy {
    pub approved: bool,
    pub approved_hosts: BTreeSet<String>,
    pub signature: String,
}

struct ScopedEvent {
    mod_id: String,
    owner_gen: u64,
    event: EventV04,
}

struct LiveWsHandle {
    tx: mpsc::SyncSender<WsMessage>,
    closed: Arc<AtomicBool>,
    stream: Option<TcpStream>,
}

#[derive(Default)]
struct Inner {
    policies: BTreeMap<String, ModNetworkPolicy>,
    retired_owners: BTreeSet<(String, u64)>,
    next_ticket: u64,
    inflight_http: BTreeMap<String, usize>,
    websockets: BTreeMap<(String, u64, u64), LiveWsHandle>,
    telemetry_window: BTreeMap<String, VecDeque<Instant>>,
    events: VecDeque<ScopedEvent>,
}

#[derive(Resource, Clone, Default)]
pub struct Phase4cBridge {
    inner: Arc<Mutex<Inner>>,
}

impl Phase4cBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configure or revoke a mod's player-approved network policy.
    /// `approved` is strictly `false` by default; passing `approved = false` revokes
    /// all future network calls for `mod_id` immediately.
    pub fn set_mod_policy(&self, mod_id: &str, allow_hosts: &[String], approved: bool) {
        let mut canonical = BTreeSet::new();
        for entry in allow_hosts {
            if let Ok(c) = validate_allow_host_entry(entry) {
                canonical.insert(c);
            }
        }
        let signature = canonical.iter().cloned().collect::<Vec<_>>().join(",");
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.policies.insert(
            mod_id.to_owned(),
            ModNetworkPolicy {
                approved,
                approved_hosts: canonical,
                signature,
            },
        );
    }

    pub fn is_mod_approved(&self, mod_id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .policies
            .get(mod_id)
            .is_some_and(|p| p.approved)
    }

    /// Check approval + exact `allow_hosts` membership for `endpoint`.
    fn check_policy_and_mode(
        inner: &Inner,
        mod_id: &str,
        endpoint: &ParsedEndpoint,
        has_localhost: bool,
        has_http: bool,
    ) -> Result<bool, String> {
        let Some(policy) = inner.policies.get(mod_id) else {
            return Err(
                "external-bridge denied: network access is off by default; approve this mod in Settings -> Code Mods".into(),
            );
        };
        if !policy.approved {
            return Err(
                "external-bridge denied: network access is off by default; approve this mod in Settings -> Code Mods".into(),
            );
        }
        if !policy.approved_hosts.contains(&endpoint.canonical_host_port) {
            return Err(format!(
                "external-bridge denied: host {} is not in approved [network].allow_hosts",
                endpoint.canonical_host_port
            ));
        }
        if endpoint.is_loopback_host {
            if !has_localhost {
                return Err(format!(
                    "external-bridge denied: loopback host {} requires net.localhost",
                    endpoint.canonical_host_port
                ));
            }
            // Loopback target -> enforce loopback-only IP check.
            Ok(true)
        } else {
            if !has_http {
                return Err(format!(
                    "external-bridge denied: non-loopback host {} requires net.http",
                    endpoint.canonical_host_port
                ));
            }
            Ok(false)
        }
    }

    fn push_event_if_active(&self, mod_id: &str, owner_gen: u64, event: EventV04) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.retired_owners.contains(&(mod_id.to_owned(), owner_gen)) {
            return;
        }
        if inner.events.len() < 1024 {
            inner.events.push_back(ScopedEvent {
                mod_id: mod_id.to_owned(),
                owner_gen,
                event,
            });
        }
    }

    fn close_ws_entry(entry: LiveWsHandle) {
        entry.closed.store(true, Ordering::SeqCst);
        if let Some(stream) = entry.stream {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

/// Resolve `endpoint` via OS DNS and validate EVERY resolved address before returning
/// the first validated `SocketAddr` (eliminating DNS rebinding TOCTOU).
fn resolve_and_validate(
    endpoint: &ParsedEndpoint,
    localhost_only: bool,
) -> Result<SocketAddr, String> {
    let addrs: Vec<SocketAddr> = (endpoint.host.as_str(), endpoint.port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS resolution failed for {}: {e}", endpoint.canonical_host_port))?
        .collect();
    if addrs.is_empty() {
        return Err(format!(
            "DNS resolution returned no addresses for {}",
            endpoint.canonical_host_port
        ));
    }
    for addr in &addrs {
        validate_resolved_ip(endpoint, addr.ip(), localhost_only)?;
    }
    Ok(addrs[0])
}

struct InflightGuard {
    inner: Arc<Mutex<Inner>>,
    mod_id: String,
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = inner.inflight_http.get_mut(&self.mod_id) {
            *count = count.saturating_sub(1);
        }
    }
}

impl Phase4cBridgeHost for Phase4cBridge {
    fn http_request(
        &self,
        owner: &OwnerScope,
        has_localhost: bool,
        has_http: bool,
        spec: HttpRequestSpec,
    ) -> Result<u64, String> {
        let endpoint = validate_http_request(&spec)?;
        if endpoint.scheme == "https" {
            return Err("https:// is not yet supported by the built-in std HTTP/1.1 worker".into());
        }
        let mod_id = owner.mod_id.to_string();
        let owner_gen = owner.generation.0;
        let (ticket, localhost_only) = {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if inner.retired_owners.contains(&(mod_id.clone(), owner_gen)) {
                return Err("owner scope is retired".into());
            }
            let localhost_only =
                Self::check_policy_and_mode(&inner, &mod_id, &endpoint, has_localhost, has_http)?;
            let count = inner.inflight_http.entry(mod_id.clone()).or_insert(0);
            if *count >= MAX_INFLIGHT_HTTP_PER_MOD {
                return Err(format!(
                    "external-bridge max in-flight HTTP requests exceeded (max {MAX_INFLIGHT_HTTP_PER_MOD} per mod)"
                ));
            }
            *count += 1;
            inner.next_ticket = inner.next_ticket.saturating_add(1);
            (inner.next_ticket, localhost_only)
        };

        let bridge = self.clone();
        let timeout_ms = if spec.timeout_ms == 0 {
            DEFAULT_HTTP_TIMEOUT_MS
        } else {
            spec.timeout_ms.clamp(MIN_HTTP_TIMEOUT_MS, MAX_HTTP_TIMEOUT_MS)
        };
        let timeout = Duration::from_millis(u64::from(timeout_ms));

        std::thread::Builder::new()
            .name(format!("nvf-ext-http-{ticket}"))
            .spawn(move || {
                let _guard = InflightGuard {
                    inner: bridge.inner.clone(),
                    mod_id: mod_id.clone(),
                };
                let event = match execute_http_once(&endpoint, localhost_only, &spec, timeout) {
                    Ok((status, headers, body)) => EventV04::NetHttpResponse {
                        owner_mod_id: mod_id.clone(),
                        ticket,
                        status,
                        headers,
                        body,
                        error: None,
                    },
                    Err(err) => EventV04::NetHttpResponse {
                        owner_mod_id: mod_id.clone(),
                        ticket,
                        status: 0,
                        headers: Vec::new(),
                        body: Vec::new(),
                        error: Some(err),
                    },
                };
                bridge.push_event_if_active(&mod_id, owner_gen, event);
            })
            .map_err(|e| format!("failed to spawn HTTP worker thread: {e}"))?;

        Ok(ticket)
    }

    fn ws_connect(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        has_localhost: bool,
        has_http: bool,
        url: String,
    ) -> Result<(), String> {
        let endpoint = parse_ws_url(&url)?;
        if endpoint.scheme == "wss" {
            return Err("wss:// is not yet supported by the built-in std WebSocket worker".into());
        }
        let mod_id = owner.mod_id.to_string();
        let owner_gen = owner.generation.0;
        let localhost_only = {
            let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if inner.retired_owners.contains(&(mod_id.clone(), owner_gen)) {
                return Err("owner scope is retired".into());
            }
            let localhost_only =
                Self::check_policy_and_mode(&inner, &mod_id, &endpoint, has_localhost, has_http)?;
            let open_count = inner
                .websockets
                .keys()
                .filter(|(m, _, _)| m == &mod_id)
                .count();
            if open_count >= MAX_OPEN_WS_PER_MOD {
                return Err(format!(
                    "external-bridge max open WebSockets exceeded (max {MAX_OPEN_WS_PER_MOD} per mod)"
                ));
            }
            localhost_only
        };

        let (tx, rx) = mpsc::sync_channel::<WsMessage>(MAX_WS_OUTBOUND_QUEUE);
        let closed = Arc::new(AtomicBool::new(false));
        {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            inner.websockets.insert(
                (mod_id.clone(), owner_gen, token.get()),
                LiveWsHandle {
                    tx,
                    closed: closed.clone(),
                    stream: None,
                },
            );
        }

        let bridge = self.clone();
        std::thread::Builder::new()
            .name(format!("nvf-ext-ws-{}", token.get()))
            .spawn(move || {
                run_ws_worker(
                    bridge,
                    mod_id,
                    owner_gen,
                    token,
                    endpoint,
                    localhost_only,
                    rx,
                    closed,
                );
            })
            .map_err(|e| format!("failed to spawn WebSocket worker thread: {e}"))?;
        Ok(())
    }

    fn ws_send(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        msg: WsMessage,
    ) -> Result<(), String> {
        validate_ws_message(&msg)?;
        let key = (owner.mod_id.to_string(), owner.generation.0, token.get());
        let tx = {
            let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(ws) = inner.websockets.get(&key) else {
                return Err(format!("WebSocket handle {} not found", token.get()));
            };
            if ws.closed.load(Ordering::SeqCst) {
                return Err("WebSocket is closed".into());
            }
            ws.tx.clone()
        };
        tx.try_send(msg)
            .map_err(|e| format!("WebSocket outbound queue full or closed: {e}"))
    }

    fn ws_close(&self, owner: &OwnerScope, token: HandleToken) -> Result<(), String> {
        let key = (owner.mod_id.to_string(), owner.generation.0, token.get());
        let removed = {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            inner.websockets.remove(&key)
        };
        if let Some(entry) = removed {
            Self::close_ws_entry(entry);
            Ok(())
        } else {
            Err(format!("WebSocket handle {} not found", token.get()))
        }
    }

    fn telemetry_broadcast(
        &self,
        owner: &OwnerScope,
        channel: String,
        payload: Vec<u8>,
    ) -> Result<(), String> {
        validate_telemetry(&channel, &payload)?;
        let mod_id = owner.mod_id.to_string();
        let target_addr: SocketAddr = {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(policy) = inner.policies.get(&mod_id) else {
                return Err(
                    "external-bridge denied: network access is off by default; approve this mod in Settings -> Code Mods".into(),
                );
            };
            if !policy.approved {
                return Err(
                    "external-bridge denied: network access is off by default; approve this mod in Settings -> Code Mods".into(),
                );
            }
            // Pick the first explicitly approved loopback `host:port` target.
            let loopback_target = policy
                .approved_hosts
                .iter()
                .find_map(|entry| {
                    let addrs: Vec<SocketAddr> = entry.to_socket_addrs().ok()?.collect();
                    addrs.into_iter().find(|a| is_loopback_ip(a.ip()))
                })
                .ok_or_else(|| {
                    "telemetry-broadcast requires an approved loopback host:port in [network].allow_hosts".to_owned()
                })?;

            let now = Instant::now();
            let window = inner.telemetry_window.entry(mod_id).or_default();
            while window
                .front()
                .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(1))
            {
                window.pop_front();
            }
            if window.len() >= MAX_TELEMETRY_PER_SEC_PER_MOD {
                return Err(format!(
                    "telemetry-broadcast rate limit exceeded (max {MAX_TELEMETRY_PER_SEC_PER_MOD}/s)"
                ));
            }
            window.push_back(now);
            loopback_target
        };

        let bind_addr = match target_addr.ip() {
            IpAddr::V4(_) => "127.0.0.1:0",
            IpAddr::V6(_) => "[::1]:0",
        };
        let sock = UdpSocket::bind(bind_addr)
            .map_err(|e| format!("telemetry loopback UDP bind failed: {e}"))?;
        let mut datagram = Vec::with_capacity(2 + channel.len() + payload.len());
        datagram.extend_from_slice(&(channel.len() as u16).to_le_bytes());
        datagram.extend_from_slice(channel.as_bytes());
        datagram.extend_from_slice(&payload);
        sock.send_to(&datagram, target_addr)
            .map_err(|e| format!("telemetry loopback UDP send failed: {e}"))?;
        Ok(())
    }

    fn release_handles(&self, owner: &OwnerScope, released: &[(HandleToken, OwnedResource)]) {
        let mut to_close = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            for (tok, res) in released {
                if res.kind == HandleKind::WebSocket {
                    if let Some(entry) = inner.websockets.remove(&(
                        owner.mod_id.to_string(),
                        owner.generation.0,
                        tok.get(),
                    )) {
                        to_close.push(entry);
                    }
                }
            }
        }
        for entry in to_close {
            Self::close_ws_entry(entry);
        }
    }

    fn retire_owner(&self, owner: &OwnerScope) {
        let mod_id = owner.mod_id.to_string();
        let owner_gen = owner.generation.0;
        let mut to_close = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            inner.retired_owners.insert((mod_id.clone(), owner_gen));
            let keys: Vec<_> = inner
                .websockets
                .keys()
                .filter(|(m, g, _)| m == &mod_id && *g == owner_gen)
                .cloned()
                .collect();
            for k in keys {
                if let Some(entry) = inner.websockets.remove(&k) {
                    to_close.push(entry);
                }
            }
            inner
                .events
                .retain(|e| !(e.mod_id == mod_id && e.owner_gen == owner_gen));
        }
        for entry in to_close {
            Self::close_ws_entry(entry);
        }
    }

    fn drain_events(&self) -> Vec<EventV04> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::with_capacity(inner.events.len());
        while let Some(se) = inner.events.pop_front() {
            if !inner.retired_owners.contains(&(se.mod_id, se.owner_gen)) {
                out.push(se.event);
            }
        }
        out
    }
}

type HttpResponseParts = (u16, Vec<(String, String)>, Vec<u8>);

/// Minimal HTTP/1.1 client over validated `SocketAddr`. NEVER follows 3xx redirects.
fn execute_http_once(
    endpoint: &ParsedEndpoint,
    localhost_only: bool,
    spec: &HttpRequestSpec,
    timeout: Duration,
) -> Result<HttpResponseParts, String> {
    let addr = resolve_and_validate(endpoint, localhost_only)?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("HTTP connect to {addr} failed: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: NVForever-CodeMod/0.4\r\n",
        spec.method.as_str(),
        endpoint.path_and_query,
        endpoint.canonical_host_port
    );
    let mut has_content_len = false;
    for h in &spec.headers {
        if h.name.eq_ignore_ascii_case("host") || h.name.eq_ignore_ascii_case("connection") {
            continue;
        }
        if h.name.eq_ignore_ascii_case("content-length") {
            has_content_len = true;
        }
        req.push_str(&format!("{}: {}\r\n", h.name, h.value));
    }
    if !spec.body.is_empty() && !has_content_len {
        req.push_str(&format!("Content-Length: {}\r\n", spec.body.len()));
    }
    req.push_str("\r\n");

    let mut wire = req.into_bytes();
    if !spec.body.is_empty() {
        wire.extend_from_slice(&spec.body);
    }
    stream
        .write_all(&wire)
        .map_err(|e| format!("HTTP request write failed: {e}"))?;
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    let n = reader
        .read_line(&mut status_line)
        .map_err(|e| format!("HTTP status read failed: {e}"))?;
    if n == 0 {
        return Err("HTTP server closed connection before status line".into());
    }
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("malformed HTTP status line: {:?}", status_line.trim()))?;

    let mut headers = Vec::new();
    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for _ in 0..128 {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("HTTP header read failed: {e}"))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let name = k.trim().to_owned();
            let val = v.trim().to_owned();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = val.parse::<usize>().ok();
            } else if name.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            if headers.len() < 64 {
                headers.push((name, val));
            }
        }
    }

    let mut body = Vec::new();
    if spec.method != fnv_codemod::phase4c_bridge::HttpMethod::Head {
        if is_chunked {
            read_chunked_body(&mut reader, &mut body)?;
        } else if let Some(len) = content_length {
            if len > MAX_HTTP_RESPONSE_BODY_BYTES {
                return Err(format!(
                    "HTTP response Content-Length ({len}) exceeds max {MAX_HTTP_RESPONSE_BODY_BYTES} bytes"
                ));
            }
            body.resize(len, 0);
            reader
                .read_exact(&mut body)
                .map_err(|e| format!("HTTP response body read failed: {e}"))?;
        } else {
            let mut limited = reader.take((MAX_HTTP_RESPONSE_BODY_BYTES + 1) as u64);
            limited
                .read_to_end(&mut body)
                .map_err(|e| format!("HTTP response body read failed: {e}"))?;
            if body.len() > MAX_HTTP_RESPONSE_BODY_BYTES {
                return Err(format!(
                    "HTTP response body exceeded max {MAX_HTTP_RESPONSE_BODY_BYTES} bytes"
                ));
            }
        }
    }

    Ok((status, headers, body))
}

fn read_chunked_body<R: BufRead>(reader: &mut R, out: &mut Vec<u8>) -> Result<(), String> {
    loop {
        let mut size_line = String::new();
        let n = reader
            .read_line(&mut size_line)
            .map_err(|e| format!("chunked size read failed: {e}"))?;
        if n == 0 {
            break;
        }
        let hex = size_line.trim().split(';').next().unwrap_or("");
        let chunk_len = usize::from_str_radix(hex, 16)
            .map_err(|_| format!("invalid chunked hex length {hex:?}"))?;
        if chunk_len == 0 {
            break;
        }
        if out.len().saturating_add(chunk_len) > MAX_HTTP_RESPONSE_BODY_BYTES {
            return Err(format!(
                "chunked HTTP response exceeded max {MAX_HTTP_RESPONSE_BODY_BYTES} bytes"
            ));
        }
        let start = out.len();
        out.resize(start + chunk_len, 0);
        reader
            .read_exact(&mut out[start..])
            .map_err(|e| format!("chunked payload read failed: {e}"))?;
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_ws_worker(
    bridge: Phase4cBridge,
    mod_id: String,
    owner_gen: u64,
    token: HandleToken,
    endpoint: ParsedEndpoint,
    localhost_only: bool,
    rx: mpsc::Receiver<WsMessage>,
    closed: Arc<AtomicBool>,
) {
    let close_result = (|| -> Result<(u16, String), String> {
        let addr = resolve_and_validate(&endpoint, localhost_only)?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| format!("WS connect to {addr} failed: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        // RFC 6455 HTTP Upgrade handshake.
        let key_bytes = [
            0x4e, 0x56, 0x46, 0x34, 0x2d, 0x57, 0x53, 0x2d,
            (token.get() & 0xff) as u8,
            ((token.get() >> 8) & 0xff) as u8,
            0x6b, 0x65, 0x79, 0x21, 0x01, 0x02,
        ];
        let ws_key = base64_encode(&key_bytes);
        let expected_accept = ws_accept_key(&ws_key);
        let handshake = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
            endpoint.path_and_query, endpoint.canonical_host_port, ws_key
        );
        stream
            .write_all(handshake.as_bytes())
            .map_err(|e| format!("WS handshake write failed: {e}"))?;
        let _ = stream.flush();

        // Read 101 Switching Protocols response headers.
        let mut resp_buf = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !resp_buf.windows(4).any(|w| w == b"\r\n\r\n") {
            if closed.load(Ordering::SeqCst) {
                return Ok((1000, "closed".into()));
            }
            if Instant::now() > deadline || resp_buf.len() > 8192 {
                return Err("WS handshake timed out or header too large".into());
            }
            let mut byte = [0u8; 1];
            match stream.read(&mut byte) {
                Ok(0) => return Err("WS server closed during handshake".into()),
                Ok(1) => resp_buf.push(byte[0]),
                Ok(_) => {}
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(format!("WS handshake read failed: {e}")),
            }
        }
        let header_text = String::from_utf8_lossy(&resp_buf);
        let first_line = header_text.lines().next().unwrap_or("");
        if !first_line.contains(" 101 ") {
            return Err(format!("WS server did not upgrade: {first_line}"));
        }
        let accept_ok = header_text.lines().any(|line| {
            line.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("sec-websocket-accept")
                    && v.trim() == expected_accept
            })
        });
        if !accept_ok {
            return Err("WS server returned invalid Sec-WebSocket-Accept".into());
        }

        // Store cloned TcpStream handle so ws_close/retire_owner can immediately interrupt I/O.
        if let Ok(cloned) = stream.try_clone() {
            let mut inner = bridge.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = inner
                .websockets
                .get_mut(&(mod_id.clone(), owner_gen, token.get()))
            {
                entry.stream = Some(cloned);
            } else {
                // Already closed/retired while connecting!
                let _ = stream.shutdown(Shutdown::Both);
                return Ok((1000, "retired".into()));
            }
        }

        // Main non-blocking poll loop: drain outbound messages and read inbound frames.
        loop {
            if closed.load(Ordering::SeqCst) {
                let _ = write_ws_frame(&mut stream, 0x8, &1000u16.to_be_bytes());
                return Ok((1000, "closed".into()));
            }
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    WsMessage::Text(text) => {
                        write_ws_frame(&mut stream, 0x1, text.as_bytes())
                            .map_err(|e| format!("WS send failed: {e}"))?;
                    }
                    WsMessage::Binary(bytes) => {
                        write_ws_frame(&mut stream, 0x2, &bytes)
                            .map_err(|e| format!("WS send failed: {e}"))?;
                    }
                }
            }
            match read_ws_frame(&mut stream)? {
                None => {}
                Some((0x1, data)) => {
                    let text = String::from_utf8_lossy(&data).into_owned();
                    bridge.push_event_if_active(
                        &mod_id,
                        owner_gen,
                        EventV04::NetWsMessage {
                            owner_mod_id: mod_id.clone(),
                            handle: token,
                            payload: NetWsPayload::Text(text),
                        },
                    );
                }
                Some((0x2, data)) => {
                    bridge.push_event_if_active(
                        &mod_id,
                        owner_gen,
                        EventV04::NetWsMessage {
                            owner_mod_id: mod_id.clone(),
                            handle: token,
                            payload: NetWsPayload::Binary(data),
                        },
                    );
                }
                Some((0x9, ping_data)) => {
                    let _ = write_ws_frame(&mut stream, 0xA, &ping_data);
                }
                Some((0x8, close_data)) => {
                    let (code, reason) = if close_data.len() >= 2 {
                        let code = u16::from_be_bytes([close_data[0], close_data[1]]);
                        let reason = String::from_utf8_lossy(&close_data[2..]).into_owned();
                        (code, reason)
                    } else {
                        (1000, String::new())
                    };
                    let _ = write_ws_frame(&mut stream, 0x8, &code.to_be_bytes());
                    return Ok((code, reason));
                }
                Some(_) => {}
            }
        }
    })();

    closed.store(true, Ordering::SeqCst);
    {
        let mut inner = bridge.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner
            .websockets
            .remove(&(mod_id.clone(), owner_gen, token.get()));
    }
    let (code, reason) = match close_result {
        Ok((c, r)) => (c, r),
        Err(err) => (1006, err),
    };
    bridge.push_event_if_active(
        &mod_id,
        owner_gen,
        EventV04::NetWsClosed {
            owner_mod_id: mod_id.clone(),
            handle: token,
            code,
            reason,
        },
    );
}

fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(14);
    header.push(0x80 | (opcode & 0x0f));
    let len = payload.len();
    if len <= 125 {
        header.push(0x80 | (len as u8));
    } else if len <= 65535 {
        header.push(0x80 | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = [0x37u8, 0xfa, 0x21, 0x3d];
    header.extend_from_slice(&mask);
    stream.write_all(&header)?;
    let masked: Vec<u8> = payload
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ mask[i % 4])
        .collect();
    stream.write_all(&masked)?;
    stream.flush()
}

fn read_ws_frame(stream: &mut TcpStream) -> Result<Option<(u8, Vec<u8>)>, String> {
    let mut hdr = [0u8; 2];
    match stream.read(&mut hdr[..1]) {
        Ok(0) => return Err("peer closed connection".into()),
        Ok(1) => {}
        Ok(_) => unreachable!(),
        Err(e)
            if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut =>
        {
            return Ok(None);
        }
        Err(e) => return Err(format!("WS read failed: {e}")),
    }
    stream
        .read_exact(&mut hdr[1..2])
        .map_err(|e| format!("WS header read failed: {e}"))?;
    let opcode = hdr[0] & 0x0f;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = u64::from(hdr[1] & 0x7f);
    if len == 126 {
        let mut ext = [0u8; 2];
        stream
            .read_exact(&mut ext)
            .map_err(|e| format!("WS ext16 read failed: {e}"))?;
        len = u64::from(u16::from_be_bytes(ext));
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream
            .read_exact(&mut ext)
            .map_err(|e| format!("WS ext64 read failed: {e}"))?;
        len = u64::from_be_bytes(ext);
    }
    if len > MAX_WS_MESSAGE_BYTES as u64 {
        return Err(format!(
            "WS frame length {len} exceeds max {MAX_WS_MESSAGE_BYTES} bytes"
        ));
    }
    let mut mask = [0u8; 4];
    if masked {
        stream
            .read_exact(&mut mask)
            .map_err(|e| format!("WS mask read failed: {e}"))?;
    }
    let mut data = vec![0u8; len as usize];
    if !data.is_empty() {
        stream
            .read_exact(&mut data)
            .map_err(|e| format!("WS payload read failed: {e}"))?;
    }
    if masked {
        for (i, b) in data.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    Ok(Some((opcode, data)))
}

/// RFC 6455 Sec-WebSocket-Accept = Base64(SHA-1(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")).
pub fn ws_accept_key(key: &str) -> String {
    let mut input = Vec::with_capacity(key.len() + 36);
    input.extend_from_slice(key.as_bytes());
    input.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let digest = sha1_digest(&input);
    base64_encode(&digest)
}

fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, h) in [h0, h1, h2, h3, h4].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&h.to_be_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b2 & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Bevy plugin that drains non-blocking `Phase4cBridge` HTTP/WS events each tick
/// into owner-scoped `events-v04`.
pub struct CodemodPhase4cBridgePlugin;

impl Plugin for CodemodPhase4cBridgePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            drain_phase4c_bridge_events
                .in_set(crate::PlaySet::Scripts)
                .after(crate::ScriptStep::CodeModPhase4b)
                .before(crate::ScriptStep::After),
        );
    }
}

fn drain_phase4c_bridge_events(
    bridge: Option<Res<Phase4cBridge>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    let events = bridge.drain_events();
    if events.is_empty() {
        return;
    }
    let (Some(script), Some(sim)) = (script.as_deref_mut(), sim.as_deref_mut()) else {
        return;
    };
    let Some(rt) = script.rt.as_mut() else {
        return;
    };
    for event in events {
        crate::codemods::dispatch_event_v04(rt, sim, event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase4c_bridge::{HttpHeader, HttpMethod};
    use std::net::TcpListener;

    fn owner(id: &str, gen: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            id,
            InstanceGeneration(gen),
            TierKind::Gameplay,
        )
    }

    fn wait_for_events(bridge: &Phase4cBridge, min_count: usize) -> Vec<EventV04> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut out = Vec::new();
        while Instant::now() < deadline && out.len() < min_count {
            out.extend(bridge.drain_events());
            if out.len() < min_count {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        out
    }

    #[test]
    fn default_off_denial_and_unapproved_host_rejection() {
        let bridge = Phase4cBridge::new();
        let o = owner("net-mod", 1);
        let req = HttpRequestSpec {
            method: HttpMethod::Get,
            url: "http://127.0.0.1:8080/ping".into(),
            headers: vec![],
            body: vec![],
            timeout_ms: 1000,
        };
        // Strictly denied before explicit player approval!
        let err = bridge.http_request(&o, true, true, req.clone()).unwrap_err();
        assert!(err.contains("off by default"));

        // Even with allow_hosts set, approved=false still denies!
        bridge.set_mod_policy("net-mod", &["127.0.0.1:8080".into()], false);
        assert!(bridge.http_request(&o, true, true, req.clone()).is_err());

        // Approve only 127.0.0.1:8080 -> unapproved port/host is denied.
        bridge.set_mod_policy("net-mod", &["127.0.0.1:8080".into()], true);
        let bad_host = HttpRequestSpec {
            url: "http://127.0.0.1:9999/ping".into(),
            ..req
        };
        assert!(bridge.http_request(&o, true, true, bad_host).is_err());

        // Private LAN IP is denied for net.localhost (requires net.http + SSRF guard).
        bridge.set_mod_policy("net-mod", &["192.168.1.50:80".into()], true);
        let lan_req = HttpRequestSpec {
            method: HttpMethod::Get,
            url: "http://192.168.1.50:80/secret".into(),
            headers: vec![],
            body: vec![],
            timeout_ms: 1000,
        };
        assert!(bridge.http_request(&o, true, false, lan_req).is_err());

        // net.localhost-only strictly rejects public hosts even when listed in allow_hosts.
        bridge.set_mod_policy(
            "net-mod",
            &["127.0.0.1:8080".into(), "93.184.216.34:80".into()],
            true,
        );
        let pub_req = HttpRequestSpec {
            method: HttpMethod::Get,
            url: "http://93.184.216.34:80/public".into(),
            headers: vec![],
            body: vec![],
            timeout_ms: 1000,
        };
        let err = bridge.http_request(&o, true, false, pub_req).unwrap_err();
        assert!(err.contains("requires net.http"), "got: {err}");

        // net.http-only strictly rejects loopback hosts even when listed in allow_hosts.
        let loopback_req = HttpRequestSpec {
            method: HttpMethod::Get,
            url: "http://127.0.0.1:8080/ping".into(),
            headers: vec![],
            body: vec![],
            timeout_ms: 1000,
        };
        let err = bridge.http_request(&o, false, true, loopback_req).unwrap_err();
        assert!(err.contains("requires net.localhost"), "got: {err}");
        let tok = HandleToken::new(91).unwrap();
        let err = bridge
            .ws_connect(&o, tok, false, true, "ws://127.0.0.1:8080/live".into())
            .unwrap_err();
        assert!(err.contains("requires net.localhost"), "got: {err}");
    }

    #[test]
    fn loopback_http_get_post_and_3xx_non_redirect() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 2048];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let req = String::from_utf8_lossy(&raw).into_owned();
                if req.starts_with("POST /echo ") {
                    let header_end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    while raw.len() < header_end + b"hello".len() {
                        let n = stream.read(&mut buf).unwrap();
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&buf[..n]);
                    }
                    let body = "ok-post";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Test: yes\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                } else {
                    let resp = "HTTP/1.1 302 Found\r\nLocation: http://evil.invalid:80/\r\nContent-Length: 0\r\n\r\n";
                    stream.write_all(resp.as_bytes()).unwrap();
                }
                let _ = stream.flush();
                let _ = stream.shutdown(Shutdown::Write);
            }
        });

        let bridge = Phase4cBridge::new();
        let o = owner("http-mod", 1);
        bridge.set_mod_policy("http-mod", &[addr.to_string()], true);

        let t1 = bridge
            .http_request(
                &o,
                true,
                false,
                HttpRequestSpec {
                    method: HttpMethod::Post,
                    url: format!("http://{addr}/echo"),
                    headers: vec![HttpHeader {
                        name: "Content-Type".into(),
                        value: "text/plain".into(),
                    }],
                    body: b"hello".to_vec(),
                    timeout_ms: 2000,
                },
            )
            .unwrap();
        let t2 = bridge
            .http_request(
                &o,
                true,
                false,
                HttpRequestSpec {
                    method: HttpMethod::Get,
                    url: format!("http://{addr}/redir"),
                    headers: vec![],
                    body: vec![],
                    timeout_ms: 2000,
                },
            )
            .unwrap();

        let events = wait_for_events(&bridge, 2);
        server.join().unwrap();
        assert_eq!(events.len(), 2);

        let mut got_post = false;
        let mut got_302 = false;
        for ev in events {
            if let EventV04::NetHttpResponse {
                ticket,
                status,
                body,
                error,
                ..
            } = ev
            {
                assert!(error.is_none(), "unexpected HTTP error: {error:?}");
                if ticket == t1 {
                    assert_eq!(status, 200);
                    assert_eq!(body, b"ok-post");
                    got_post = true;
                } else if ticket == t2 {
                    // 302 returned directly without following redirect!
                    assert_eq!(status, 302);
                    got_302 = true;
                }
            }
        }
        assert!(got_post && got_302);
    }

    #[test]
    fn loopback_websocket_handshake_send_recv_and_close() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 2048];
            let n = stream.read(&mut req_buf).unwrap();
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let key = req
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("sec-websocket-key")
                        .then(|| v.trim().to_owned())
                })
                .unwrap();
            let accept = ws_accept_key(&key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            stream.write_all(resp.as_bytes()).unwrap();

            // Read client masked text frame and echo back unmasked server text frame.
            let (opcode, payload) = read_ws_frame(&mut stream).unwrap().unwrap();
            assert_eq!(opcode, 0x1);
            assert_eq!(payload, b"hello-ws");
            let mut echo = vec![0x81u8, payload.len() as u8];
            echo.extend_from_slice(&payload);
            stream.write_all(&echo).unwrap();

            // Send close frame (1000 "bye").
            let close = [0x88u8, 5, 0x03, 0xE8, b'b', b'y', b'e'];
            stream.write_all(&close).unwrap();
        });

        let bridge = Phase4cBridge::new();
        let o = owner("ws-mod", 1);
        bridge.set_mod_policy("ws-mod", &[addr.to_string()], true);
        let tok = HandleToken::new(7).unwrap();
        bridge
            .ws_connect(&o, tok, true, false, format!("ws://{addr}/live"))
            .unwrap();
        bridge
            .ws_send(&o, tok, WsMessage::Text("hello-ws".into()))
            .unwrap();

        let events = wait_for_events(&bridge, 2);
        server.join().unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            EventV04::NetWsMessage { handle, payload: NetWsPayload::Text(t), .. }
            if *handle == tok && t == "hello-ws"
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            EventV04::NetWsClosed { handle, code: 1000, reason, .. }
            if *handle == tok && reason == "bye"
        )));
    }

    #[test]
    fn loopback_udp_telemetry_broadcast_and_owner_retirement_drops_late_http() {
        // 1. Loopback UDP telemetry packet receipt.
        let recv_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        recv_sock
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let udp_addr = recv_sock.local_addr().unwrap();

        let bridge = Phase4cBridge::new();
        let o = owner("rig-mod", 1);
        bridge.set_mod_policy("rig-mod", &[udp_addr.to_string()], true);
        bridge
            .telemetry_broadcast(&o, "sim/motion".into(), b"rpm=4200".to_vec())
            .unwrap();

        let mut pkt = [0u8; 256];
        let (len, _) = recv_sock.recv_from(&mut pkt).unwrap();
        let ch_len = u16::from_le_bytes([pkt[0], pkt[1]]) as usize;
        assert_eq!(&pkt[2..2 + ch_len], b"sim/motion");
        assert_eq!(&pkt[2 + ch_len..len], b"rpm=4200");

        // 2. Owner retirement drops late HTTP response for gen 1 while gen 2 works.
        let slow_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_addr = slow_listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = slow_listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(120));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nlate");
        });
        bridge.set_mod_policy("rig-mod", &[slow_addr.to_string()], true);
        bridge
            .http_request(
                &o,
                true,
                false,
                HttpRequestSpec {
                    method: HttpMethod::Get,
                    url: format!("http://{slow_addr}/slow"),
                    headers: vec![],
                    body: vec![],
                    timeout_ms: 2000,
                },
            )
            .unwrap();
        // Retire gen 1 BEFORE server responds!
        bridge.retire_owner(&o);
        server.join().unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert!(bridge.drain_events().is_empty());
    }
}
