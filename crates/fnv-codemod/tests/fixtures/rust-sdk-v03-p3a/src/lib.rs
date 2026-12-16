use nvforever_codemod::types::Vec3;
use nvforever_codemod::v02::Quat;
use nvforever_codemod::v03::{
    coop_net, events_v03, CodeModV03, EventKindV03, EventV03, ReplicatedEntityKind,
    ReplicatedEntitySpec,
};
use nvforever_codemod::{export_codemod_v03, log};

struct P3aFixture;

impl CodeModV03 for P3aFixture {
    fn init() -> Result<(), String> {
        let status = coop_net::get_lobby_status();
        log::write(
            log::Level::Info,
            &format!("lobby:connected={}:host={}", status.connected, status.is_host),
        );
        events_v03::subscribe_v03(EventKindV03::NetMessage);
        events_v03::subscribe_v03(EventKindV03::ReplicatedStateChanged);
        events_v03::subscribe_v03(EventKindV03::ReplicatedEntityUpdated);
        events_v03::subscribe_v03(EventKindV03::PeerJoined);
        events_v03::subscribe_v03(EventKindV03::PeerLeft);

        coop_net::send_to_peer(1, "chat", b"hello-peer", true).map_err(|e| e.message)?;
        coop_net::send_to_host("ping", b"hi-host", false).map_err(|e| e.message)?;
        coop_net::broadcast("world", b"sync-all", true).map_err(|e| e.message)?;

        coop_net::set_replicated_state("weather", "preset", b"radstorm")
            .map_err(|e| e.message)?;
        coop_net::set_replicated_state("quest", "stage", b"20").map_err(|e| e.message)?;
        coop_net::delete_replicated_state("quest", "stage").map_err(|e| e.message)?;

        let handle = coop_net::register_replicated_entity(&ReplicatedEntitySpec {
            entity_key: "buggy-alpha".into(),
            kind: ReplicatedEntityKind::Vehicle,
            pos: Vec3 {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
            rot: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            vel: Vec3 {
                x: 5.0,
                y: 0.0,
                z: 0.0,
            },
            meta: b"mk1".to_vec(),
        })
        .map_err(|e| e.message)?;

        coop_net::update_replicated_entity(
            handle,
            Vec3 {
                x: 15.0,
                y: 25.0,
                z: 30.0,
            },
            Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            Vec3 {
                x: 6.0,
                y: 0.0,
                z: 0.0,
            },
            Some(b"mk2"),
        )
        .map_err(|e| e.message)?;

        coop_net::remove_replicated_entity(handle).map_err(|e| e.message)?;
        Ok(())
    }

    fn on_event_v03(event: EventV03) {
        match event {
            EventV03::NetMessage(m) => {
                log::write(
                    log::Level::Info,
                    &format!(
                        "ev3:net:peer={}:ch={}:len={}:rel={}",
                        m.sender_peer,
                        m.channel,
                        m.payload.len(),
                        m.reliable
                    ),
                );
            }
            EventV03::ReplicatedStateChanged(s) => {
                log::write(
                    log::Level::Info,
                    &format!(
                        "ev3:state:{}.{}:has={}",
                        s.table_key,
                        s.entry_key,
                        s.value.is_some()
                    ),
                );
            }
            EventV03::ReplicatedEntityUpdated(e) => {
                log::write(
                    log::Level::Info,
                    &format!("ev3:entity:{}:removed={}", e.entity_key, e.removed),
                );
            }
            EventV03::PeerJoined(p) => {
                log::write(
                    log::Level::Info,
                    &format!("ev3:join:{}:{}", p.peer.peer_id, p.peer.name),
                );
            }
            EventV03::PeerLeft(p) => {
                log::write(log::Level::Info, &format!("ev3:left:{}", p.peer_id));
            }
            EventV03::PortalTraversed(_)
            | EventV03::InteropTopic(_)
            | EventV03::UiMenu(_)
            | EventV03::SimAgentTick(_)
            | EventV03::SimAgentMaterialized(_)
            | EventV03::SimAgentDematerialized(_) => {}
        }
    }
}

export_codemod_v03!(P3aFixture);
