//! Code Mods API 0.4 — Cut 4B Pillar 5 (`external-bridge`, capabilities `net.localhost`
//! and `net.http` — STRICTLY OFF BY DEFAULT).
//!
//! Provides strict URL/host/IP validation, SSRF & DNS-rebinding guards, bounded payload
//! limits, and the `Phase4cBridgeHost` trait bridging Wasm/Luau guests to the non-blocking
//! background HTTP/WebSocket/UDP worker in `nvf-play`.

use crate::modifiers::OwnerScope;
use crate::owned_handles::{HandleToken, OwnedResource};
use crate::phase4b::EventV04;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;

pub const MAX_HTTP_URL_BYTES: usize = 2048;
pub const MAX_HTTP_HEADERS: usize = 32;
pub const MAX_HTTP_HEADER_NAME_BYTES: usize = 128;
pub const MAX_HTTP_HEADER_VALUE_BYTES: usize = 4096;
pub const MAX_HTTP_REQUEST_BODY_BYTES: usize = 1024 * 1024;
pub const MAX_HTTP_RESPONSE_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const DEFAULT_HTTP_TIMEOUT_MS: u32 = 5_000;
pub const MIN_HTTP_TIMEOUT_MS: u32 = 250;
pub const MAX_HTTP_TIMEOUT_MS: u32 = 30_000;
pub const MAX_INFLIGHT_HTTP_PER_MOD: usize = 8;
pub const MAX_OPEN_WS_PER_MOD: usize = 4;
pub const MAX_WS_MESSAGE_BYTES: usize = 256 * 1024;
pub const MAX_WS_OUTBOUND_QUEUE: usize = 64;
pub const MAX_TELEMETRY_CHANNEL_BYTES: usize = 64;
pub const MAX_TELEMETRY_PAYLOAD_BYTES: usize = 8192;
pub const MAX_TELEMETRY_PER_SEC_PER_MOD: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequestSpec {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<HttpHeader>,
    pub body: Vec<u8>,
    pub timeout_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedEndpoint {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
    pub canonical_host_port: String,
    pub is_loopback_host: bool,
    pub is_ip_literal: bool,
}

/// Strictly parse an `http://` or `https://` URL without credentials, whitespace,
/// or control characters.
pub fn parse_http_url(url: &str) -> Result<ParsedEndpoint, String> {
    parse_url_with_schemes(url, &["http", "https"])
}

/// Strictly parse a `ws://` or `wss://` URL without credentials, whitespace,
/// or control characters.
pub fn parse_ws_url(url: &str) -> Result<ParsedEndpoint, String> {
    parse_url_with_schemes(url, &["ws", "wss"])
}

fn parse_url_with_schemes(url: &str, allowed_schemes: &[&str]) -> Result<ParsedEndpoint, String> {
    if url.is_empty() || url.len() > MAX_HTTP_URL_BYTES {
        return Err(format!("URL length must be 1..={MAX_HTTP_URL_BYTES} bytes"));
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("URL must not contain whitespace or control characters".into());
    }
    let Some((scheme_raw, rest)) = url.split_once("://") else {
        return Err("URL must include a valid scheme (e.g. http:// or ws://)".into());
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if !allowed_schemes.contains(&scheme.as_str()) {
        return Err(format!("unsupported URL scheme {scheme:?}"));
    }
    let (authority, path_and_query) = match rest.find(['/', '?', '#']) {
        Some(idx) => {
            let (auth, tail) = rest.split_at(idx);
            let tail_no_frag = tail.split('#').next().unwrap_or(tail);
            let pq = if tail_no_frag.is_empty() || tail_no_frag.starts_with('?') {
                format!("/{tail_no_frag}")
            } else {
                tail_no_frag.to_owned()
            };
            (auth, pq)
        }
        None => (rest, "/".to_owned()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("URL authority must be non-empty and must not contain credentials".into());
    }
    let default_port: u16 = match scheme.as_str() {
        "https" | "wss" => 443,
        _ => 80,
    };
    let (host, port, canonical_host, is_ip_literal) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_str, after_close)) = after_open.split_once(']') else {
            return Err("unterminated IPv6 literal in URL".into());
        };
        let addr: Ipv6Addr = ipv6_str
            .parse()
            .map_err(|_| format!("invalid IPv6 address {ipv6_str:?} in URL"))?;
        let port = if after_close.is_empty() {
            default_port
        } else if let Some(p) = after_close.strip_prefix(':') {
            let parsed: u16 = p.parse().map_err(|_| format!("invalid port {p:?} in URL"))?;
            if parsed == 0 {
                return Err("URL port must be 1..=65535".into());
            }
            parsed
        } else {
            return Err("invalid characters after IPv6 literal in URL".into());
        };
        (addr.to_string(), port, format!("[{addr}]"), true)
    } else {
        let (host_raw, port) = if let Some((h, p)) = authority.rsplit_once(':') {
            let parsed: u16 = p.parse().map_err(|_| format!("invalid port {p:?} in URL"))?;
            if parsed == 0 {
                return Err("URL port must be 1..=65535".into());
            }
            (h, parsed)
        } else {
            (authority, default_port)
        };
        if host_raw.is_empty() || host_raw.contains(':') || host_raw.contains('*') {
            return Err(format!("invalid host {host_raw:?} in URL"));
        }
        let lower = host_raw.to_ascii_lowercase();
        if let Ok(ipv4) = lower.parse::<Ipv4Addr>() {
            let s = ipv4.to_string();
            (s.clone(), port, s, true)
        } else {
            if lower.starts_with('.') || lower.ends_with('.') || lower.contains("..") {
                return Err(format!("invalid hostname {host_raw:?} in URL"));
            }
            for label in lower.split('.') {
                if label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    return Err(format!("invalid hostname label {label:?} in URL"));
                }
            }
            (lower.clone(), port, lower, false)
        }
    };
    let is_loopback_host = host == "localhost"
        || host
            .parse::<IpAddr>()
            .is_ok_and(is_loopback_ip);
    Ok(ParsedEndpoint {
        scheme,
        host,
        port,
        path_and_query,
        canonical_host_port: format!("{canonical_host}:{port}"),
        is_loopback_host,
        is_ip_literal,
    })
}

/// True if `ip` is strictly loopback (`127.0.0.0/8`, `::1`, or IPv4-mapped `::ffff:127.x.x.x`).
pub fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

/// True if `ip` is non-public and must be blocked by the SSRF guard on `net.http`
/// targets: `0.0.0.0/8` (reaches localhost on Linux), loopback, RFC1918 private LAN,
/// link-local, RFC 6598 CGNAT, IETF/benchmark/reserved IPv4, broadcast, multicast,
/// IPv6 ULA (`fc00::/7`), link-local (`fe80::/10`), site-local (`fec0::/10`),
/// documentation (`2001:db8::/32`), and IPv4-embedding/tunneling forms (IPv4-mapped
/// `::ffff:0:0/96` carrying a non-public IPv4, IPv4-compatible `::/96`, IPv4-translated
/// `::ffff:0:0:0/96`, 6to4 `2002::/16`, NAT64 well-known `64:ff9b::/96` and local-use
/// `64:ff9b:1::/48`, and Teredo `2001::/32`).
pub fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_non_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_non_public_v4(mapped);
            }
            // Deprecated IPv4-compatible `::a.b.c.d` (`::/96`, excluding `::` and `::1` handled below).
            if let Some(compat) = v6.to_ipv4() {
                return is_non_public_v4(compat);
            }
            let segs = v6.segments();
            let seg0 = segs[0];
            let is_ipv4_translated =
                segs[0] == 0 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 && segs[4] == 0xffff && segs[5] == 0;
            let is_6to4 = seg0 == 0x2002; // 2002::/16 embeds IPv4 in bytes [2..6]
            let is_nat64_well_known = seg0 == 0x0064
                && segs[1] == 0xff9b
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0
                && segs[5] == 0; // 64:ff9b::/96 (RFC 6052)
            let is_nat64_local = seg0 == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001; // 64:ff9b:1::/48 (RFC 8215)
            let is_teredo = seg0 == 0x2001 && segs[1] == 0x0000; // 2001::/32 (RFC 4380)
            let is_doc_v6 = seg0 == 0x2001 && segs[1] == 0x0db8; // 2001:db8::/32 (RFC 3849)
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg0 & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (seg0 & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (seg0 & 0xffc0) == 0xfec0 // deprecated site-local fec0::/10
                || is_ipv4_translated
                || is_6to4
                || is_nat64_well_known
                || is_nat64_local
                || is_teredo
                || is_doc_v6
        }
    }
}

fn is_non_public_v4(v4: Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    a == 0 // 0.0.0.0/8 ("this network"; routes to loopback on Linux)
        || v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_unspecified()
        || (a == 100 && (64..=127).contains(&b)) // RFC 6598 CGNAT 100.64.0.0/10
        || (a == 192 && b == 0 && c == 0) // RFC 6890 IETF protocol assignments 192.0.0.0/24
        || (a == 198 && (b == 18 || b == 19)) // RFC 2544 benchmarking 198.18.0.0/15
        || a >= 240 // RFC 1112 reserved 240.0.0.0/4
}

/// Validate a resolved IP address against the endpoint and mod capabilities.
/// - If `localhost_only` is true (`net.localhost`), ONLY `is_loopback_ip` is allowed.
/// - If `localhost_only` is false (`net.http`), ANY non-public IP (including loopback,
///   `0.0.0.0/8`, private LAN, link-local, CGNAT, 6to4, NAT64, Teredo, ULA, multicast)
///   is rejected.
pub fn validate_resolved_ip(
    endpoint: &ParsedEndpoint,
    ip: IpAddr,
    localhost_only: bool,
) -> Result<(), String> {
    if localhost_only {
        if !is_loopback_ip(ip) {
            return Err(format!(
                "net.localhost strictly requires loopback IP; resolved {ip} for {} is forbidden",
                endpoint.canonical_host_port
            ));
        }
        return Ok(());
    }
    if is_non_public_ip(ip) {
        return Err(format!(
            "SSRF guard blocked non-public resolved IP {ip} for {}",
            endpoint.canonical_host_port
        ));
    }
    Ok(())
}

pub fn validate_http_request(spec: &HttpRequestSpec) -> Result<ParsedEndpoint, String> {
    let endpoint = parse_http_url(&spec.url)?;
    if spec.headers.len() > MAX_HTTP_HEADERS {
        return Err(format!(
            "http-request exceeds max {MAX_HTTP_HEADERS} headers"
        ));
    }
    if spec.body.len() > MAX_HTTP_REQUEST_BODY_BYTES {
        return Err(format!(
            "http-request body ({} bytes) exceeds max {MAX_HTTP_REQUEST_BODY_BYTES} bytes",
            spec.body.len()
        ));
    }
    for h in &spec.headers {
        if h.name.is_empty()
            || h.name.len() > MAX_HTTP_HEADER_NAME_BYTES
            || !h
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(format!("invalid HTTP header name {:?}", h.name));
        }
        if h.value.len() > MAX_HTTP_HEADER_VALUE_BYTES
            || h.value.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
        {
            return Err(format!("invalid HTTP header value for {:?}", h.name));
        }
    }
    Ok(endpoint)
}

pub fn validate_ws_message(msg: &WsMessage) -> Result<(), String> {
    let len = match msg {
        WsMessage::Text(s) => s.len(),
        WsMessage::Binary(b) => b.len(),
    };
    if len > MAX_WS_MESSAGE_BYTES {
        return Err(format!(
            "ws-send message ({len} bytes) exceeds max {MAX_WS_MESSAGE_BYTES} bytes"
        ));
    }
    Ok(())
}

pub fn validate_telemetry(channel: &str, payload: &[u8]) -> Result<(), String> {
    if channel.is_empty()
        || channel.len() > MAX_TELEMETRY_CHANNEL_BYTES
        || !channel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
    {
        return Err(format!("invalid telemetry channel {channel:?}"));
    }
    if payload.len() > MAX_TELEMETRY_PAYLOAD_BYTES {
        return Err(format!(
            "telemetry payload ({} bytes) exceeds max {MAX_TELEMETRY_PAYLOAD_BYTES} bytes",
            payload.len()
        ));
    }
    Ok(())
}

pub trait Phase4cBridgeHost: Send + Sync {
    fn http_request(
        &self,
        owner: &OwnerScope,
        has_localhost: bool,
        has_http: bool,
        spec: HttpRequestSpec,
    ) -> Result<u64, String>;

    fn ws_connect(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        has_localhost: bool,
        has_http: bool,
        url: String,
    ) -> Result<(), String>;

    fn ws_send(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        msg: WsMessage,
    ) -> Result<(), String>;

    fn ws_close(&self, owner: &OwnerScope, token: HandleToken) -> Result<(), String>;

    fn telemetry_broadcast(
        &self,
        owner: &OwnerScope,
        channel: String,
        payload: Vec<u8>,
    ) -> Result<(), String>;

    fn release_handles(&self, owner: &OwnerScope, released: &[(HandleToken, OwnedResource)]);

    fn retire_owner(&self, owner: &OwnerScope);

    fn drain_events(&self) -> Vec<EventV04>;
}

/// Test-only recording host for headless `fnv-codemod` runtime tests.
#[derive(Default)]
pub struct RecordingPhase4cBridgeHost {
    next_ticket: Mutex<u64>,
    pub calls: Mutex<Vec<String>>,
    pub events: Mutex<Vec<EventV04>>,
    pub approved_mods: Mutex<std::collections::BTreeSet<String>>,
}

impl RecordingPhase4cBridgeHost {
    pub fn approve_mod(&self, mod_id: &str) {
        self.approved_mods.lock().unwrap().insert(mod_id.to_owned());
    }

    pub fn push_event(&self, event: EventV04) {
        self.events.lock().unwrap().push(event);
    }

    pub fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl Phase4cBridgeHost for RecordingPhase4cBridgeHost {
    fn http_request(
        &self,
        owner: &OwnerScope,
        _has_localhost: bool,
        _has_http: bool,
        spec: HttpRequestSpec,
    ) -> Result<u64, String> {
        if !self.approved_mods.lock().unwrap().contains(owner.mod_id.as_ref()) {
            return Err("external-bridge denied: network access is off by default".into());
        }
        let mut next = self.next_ticket.lock().unwrap();
        *next += 1;
        let ticket = *next;
        self.calls
            .lock()
            .unwrap()
            .push(format!("http:{ticket}:{}", spec.url));
        Ok(ticket)
    }

    fn ws_connect(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        _has_localhost: bool,
        _has_http: bool,
        url: String,
    ) -> Result<(), String> {
        if !self.approved_mods.lock().unwrap().contains(owner.mod_id.as_ref()) {
            return Err("external-bridge denied: network access is off by default".into());
        }
        self.calls
            .lock()
            .unwrap()
            .push(format!("ws_connect:{}:{url}", token.get()));
        Ok(())
    }

    fn ws_send(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        _msg: WsMessage,
    ) -> Result<(), String> {
        if !self.approved_mods.lock().unwrap().contains(owner.mod_id.as_ref()) {
            return Err("external-bridge denied: network access is off by default".into());
        }
        self.calls
            .lock()
            .unwrap()
            .push(format!("ws_send:{}", token.get()));
        Ok(())
    }

    fn ws_close(&self, _owner: &OwnerScope, token: HandleToken) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("ws_close:{}", token.get()));
        Ok(())
    }

    fn telemetry_broadcast(
        &self,
        owner: &OwnerScope,
        channel: String,
        payload: Vec<u8>,
    ) -> Result<(), String> {
        if !self.approved_mods.lock().unwrap().contains(owner.mod_id.as_ref()) {
            return Err("external-bridge denied: network access is off by default".into());
        }
        self.calls
            .lock()
            .unwrap()
            .push(format!("telemetry:{channel}:{}", payload.len()));
        Ok(())
    }

    fn release_handles(&self, owner: &OwnerScope, released: &[(HandleToken, OwnedResource)]) {
        self.calls.lock().unwrap().push(format!(
            "release:{}:{}:{}",
            owner.mod_id,
            owner.generation.0,
            released.len()
        ));
    }

    fn retire_owner(&self, owner: &OwnerScope) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("retire:{}:{}", owner.mod_id, owner.generation.0));
    }

    fn drain_events(&self) -> Vec<EventV04> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_and_ip_ssrf_validation() {
        let ep = parse_http_url("http://127.0.0.1:8080/api?x=1").unwrap();
        assert_eq!(ep.canonical_host_port, "127.0.0.1:8080");
        assert!(ep.is_loopback_host);
        assert_eq!(ep.path_and_query, "/api?x=1");

        // Reject wildcards, credentials, control chars, unsupported schemes.
        assert!(parse_http_url("http://*.example.com:80/").is_err());
        assert!(parse_http_url("http://user:pass@127.0.0.1:8080/").is_err());
        assert!(parse_http_url("http://127.0.0.1:8080/\r\nX-Inject: 1").is_err());
        assert!(parse_http_url("file:///etc/passwd").is_err());

        // Loopback-only strictly rejects RFC1918, link-local, multicast, public.
        let pub_ep = parse_http_url("http://example.com:80/test").unwrap();
        assert!(validate_resolved_ip(&ep, IpAddr::V4(Ipv4Addr::LOCALHOST), true).is_ok());
        assert!(validate_resolved_ip(&ep, IpAddr::V6(Ipv6Addr::LOCALHOST), true).is_ok());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), true).is_err());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), true).is_err());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1)), true).is_err());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), true).is_err());

        // net.http SSRF guard rejects private/link-local/loopback for public hostnames.
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), false).is_ok());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), false).is_err());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), false).is_err());
        assert!(validate_resolved_ip(&pub_ep, IpAddr::V4(Ipv4Addr::LOCALHOST), false).is_err());
    }

    #[test]
    fn ssrf_blocks_zero_slash_8_and_ipv4_embedded_ipv6_forms_while_allowing_public_ips() {
        let pub_ep = parse_http_url("http://example.com:80/test").unwrap();

        // 0.0.0.0/8 reaches localhost on Linux and must always be rejected.
        for addr in [
            "0.0.0.0",
            "0.1.2.3",
            "0.255.255.255",
            "100.64.0.1",
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "240.0.0.1",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(is_non_public_ip(ip), "{addr} must be non-public");
            assert!(
                validate_resolved_ip(&pub_ep, ip, false).is_err(),
                "net.http must block {addr}"
            );
        }

        // IPv4-embedded / tunneling IPv6 forms (6to4, NAT64, IPv4-mapped, Teredo, ULA, link-local).
        for addr in [
            "::1",
            "::",
            "fc00::1",
            "fd12:3456:789a::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:0.1.2.3",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "2002:7f00:0001::1",
            "2002:0a00:0001::1",
            "2002:0001:0203::1",
            "64:ff9b::127.0.0.1",
            "64:ff9b::10.0.0.1",
            "64:ff9b::0.1.2.3",
            "64:ff9b:1::1",
            "2001:0000:4136:e378:8000:63bf:3fff:fdd2",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(is_non_public_ip(ip), "{addr} must be non-public");
            assert!(
                validate_resolved_ip(&pub_ep, ip, false).is_err(),
                "net.http must block {addr}"
            );
        }

        // Genuine public IPv4, IPv4-mapped public IPv4, and public IPv6 remain allowed.
        for addr in [
            "1.1.1.1",
            "93.184.216.34",
            "::ffff:93.184.216.34",
            "2606:2800:220:1:248:1893:25c8:1946",
            "2001:4860:4860::8888",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(!is_non_public_ip(ip), "{addr} must be public");
            assert!(
                validate_resolved_ip(&pub_ep, ip, false).is_ok(),
                "net.http must allow public {addr}"
            );
        }
    }
}
