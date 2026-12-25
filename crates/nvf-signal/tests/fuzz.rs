//! Arbitrary and mutated input against everything in nvf-signal that the matchmaking
//! service or a player's typing reaches (#4948): every `FromService` frame through
//! `HostClient`/`GuestClient::on_text`, `Code::parse`, `JoinForm::parse`,
//! `BrowseQuery::parse`, the candidates' `WireCandidate::parse`, and the stand-in service's
//! `create`, `open` and socket frames (a check on the Worker's rules). None may panic;
//! valid messages round-trip.

use std::time::{Duration, Instant};

use nvf_signal::client::{GuestClient, HostClient};
use nvf_signal::code::{Code, JoinForm};
use nvf_signal::standin::{Config, StandIn};
use nvf_signal::wire::{key_hex, BrowseQuery, CreateLobby, FromService, LobbyCreated, ToService, WireCandidate, WIRE_VERSION};
use proptest::prelude::*;

fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        ".{0,40}",
        Just(String::new()),
        "[0-9a-f]{64}",
        "[0-9A-Z-]{0,9}",
        "(host|mapped|srflx|prflx|relay)",
        "[0-9.:\\[\\]a-f]{0,48}",
    ]
}

fn cand() -> impl Strategy<Value = WireCandidate> {
    (text(), text()).prop_map(|(kind, addr)| WireCandidate { kind, addr })
}

fn cands() -> impl Strategy<Value = Vec<WireCandidate>> {
    prop::collection::vec(cand(), 0..6)
}

fn peer() -> impl Strategy<Value = u32> {
    prop_oneof![0u32..8, any::<u32>()]
}

fn from_service() -> impl Strategy<Value = FromService> {
    prop_oneof![
        (text(), prop::collection::vec(peer(), 0..6)).prop_map(|(code, peers)| FromService::Hosting { code, peers }),
        peer().prop_map(|peer| FromService::Waiting { peer }),
        (peer(), text(), text(), cands(), text(), prop::option::of(text())).prop_map(|(peer, name, key, candidates, origin, edition)| FromService::Join { peer, name, key, candidates, origin, edition }),
        (text(), text(), cands()).prop_map(|(host_key, host_name, candidates)| FromService::Accepted { host_key, host_name, candidates }),
        text().prop_map(|reason| FromService::Declined { reason }),
        (prop::option::of(peer()), cands()).prop_map(|(peer, candidates)| FromService::Candidates { peer, candidates }),
        prop::option::of(peer()).prop_map(|peer| FromService::Go { peer }),
        peer().prop_map(|peer| FromService::Reconnect { peer }),
        (peer(), text()).prop_map(|(peer, path)| FromService::Connected { peer, path }),
        peer().prop_map(|peer| FromService::Left { peer }),
        prop::collection::vec(peer(), 0..6).prop_map(|peers| FromService::Helpers { peers }),
        (peer(), cands()).prop_map(|(from, candidates)| FromService::RelayAsk { from, candidates }),
        (peer(), any::<bool>(), text(), cands()).prop_map(|(helper, accept, reason, candidates)| FromService::RelayAnswer { helper, accept, reason, candidates }),
        text().prop_map(|reason| FromService::Closed { reason }),
        (text(), text()).prop_map(|(error, message)| FromService::Error { error, message }),
    ]
}

/// A JSON frame: a valid one, the same with one byte changed, cut short, or random text.
fn frame() -> impl Strategy<Value = String> {
    let valid = || from_service().prop_map(|m| serde_json::to_string(&m).unwrap());
    prop_oneof![
        3 => valid(),
        2 => (valid(), any::<prop::sample::Index>(), any::<u8>()).prop_map(|(s, i, b)| {
            let mut v = s.into_bytes();
            let i = i.index(v.len());
            v[i] = b;
            String::from_utf8_lossy(&v).into_owned()
        }),
        1 => (valid(), any::<prop::sample::Index>()).prop_map(|(s, i)| {
            let k = i.index(s.len() + 1);
            String::from_utf8_lossy(&s.as_bytes()[..k]).into_owned()
        }),
        1 => ".{0,80}",
        1 => "\\{\"type\":\"[a-z_]{0,12}\"(,\"[a-z_]{1,10}\":(null|true|-?[0-9]{1,20}|\"[^\"]{0,8}\"|\\[\\]|\\{\\}))*\\}",
    ]
}

fn host_client() -> HostClient {
    let mut h = HostClient::new("secret");
    h.hello();
    let _ = h.take_outgoing();
    h
}

fn guest_client() -> GuestClient {
    let mut g = GuestClient::new("Courier", &key_hex(&[2; 32]), &[]);
    let _ = g.take_outgoing();
    g
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn from_service_round_trips(m in from_service()) {
        let s = serde_json::to_string(&m).unwrap();
        prop_assert_eq!(serde_json::from_str::<FromService>(&s).unwrap(), m);
    }

    /// The host's and a guest's clients take any run of frames: none panics, and each
    /// answer they queue is a valid `ToService` frame.
    #[test]
    fn clients_take_any_frames(frames in prop::collection::vec(frame(), 1..12)) {
        let mut h = host_client();
        let mut g = guest_client();
        for f in &frames {
            let _ = h.on_text(f);
            let _ = g.on_text(f);
        }
        for out in h.take_outgoing().into_iter().chain(g.take_outgoing()) {
            prop_assert!(serde_json::from_str::<ToService>(&out).is_ok(), "{}", out);
        }
    }

    #[test]
    fn codes_take_any_text(s in ".{0,40}") {
        let _ = Code::parse(&s);
        let _ = JoinForm::parse(&s);
        let _ = BrowseQuery::parse(&s);
    }

    #[test]
    fn code_round_trips(r in any::<u32>()) {
        let c = Code::from_random(r);
        prop_assert_eq!(Code::parse(&c.to_string()), Some(c));
        prop_assert_eq!(Code::parse(&c.compact()), Some(c));
    }

    #[test]
    fn browse_query_takes_any_query(s in "([a-z_]{0,12}=[^&]{0,16}&?){0,8}") {
        let _ = BrowseQuery::parse(&s);
    }

    #[test]
    fn wire_candidates_take_any_text(c in cand()) {
        if let Some(parsed) = c.parse() {
            // What parses writes back to something that parses to the same candidate.
            prop_assert_eq!(WireCandidate::from(parsed).parse(), Some(parsed));
        }
    }

    /// The stand-in service: any lobby request, then any frames on a host's and a stranger's
    /// socket. Each frame it sends back is a valid `FromService`.
    #[test]
    fn standin_takes_any_requests_and_frames(
        body in prop_oneof![".{0,60}", Just(String::new())],
        code in ".{0,10}",
        host in prop::collection::vec(prop_oneof![".{0,60}", "\\{\"type\":\"[a-z_]{0,12}\"\\}"], 0..8),
        stranger in prop::collection::vec(".{0,60}", 0..4),
    ) {
        let t0 = Instant::now();
        let mut si = StandIn::new(Config::default());
        let _ = si.create(&body, t0, 1_000);
        let _ = si.info(&code);
        let _ = si.open(&code);
        let req = CreateLobby {
            wire: WIRE_VERSION,
            protocol: 138,
            build: "0.8.1".into(),
            load_order_hash: "abc".into(),
            max_players: 4,
            host_key: key_hex(&[1; 32]),
            name: "Courier".into(),
            listing: None,
            origin: None,
            plugins: Vec::new(),
            edition: None,
        };
        let (status, created) = si.create(&serde_json::to_string(&req).unwrap(), t0, 1_000);
        prop_assert_eq!(status, 200);
        let created: LobbyCreated = serde_json::from_str(&created).unwrap();
        let hc = si.open(&created.code).unwrap();
        let mut out = si.message(hc, &serde_json::to_string(&ToService::Host { wire: WIRE_VERSION, host_secret: created.host_secret }).unwrap(), t0);
        for (k, f) in host.iter().enumerate() {
            out.extend(si.message(hc, f, t0 + Duration::from_millis(k as u64)));
        }
        if let Ok(gc) = si.open(&created.code) {
            for f in &stranger {
                out.extend(si.message(gc, f, t0));
            }
        }
        for o in out {
            prop_assert!(serde_json::from_str::<FromService>(&o.text).is_ok(), "{}", o.text);
        }
    }
}
