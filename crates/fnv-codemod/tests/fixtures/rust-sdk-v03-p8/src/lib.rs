// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rust SDK API 0.3 Pillar 8 (`world-sim`) parity fixture.

use nvforever_codemod::types::Vec3;
use nvforever_codemod::v03::{
    events_v03, world_sim, CodeModV03, EventKindV03, EventV03, ReverbPreset, ReverbZoneShape,
    ReverbZoneSpec, SimAgentKind, SimAgentSpec,
};
use nvforever_codemod::export_codemod_v03;

struct P8Fixture;

impl CodeModV03 for P8Fixture {
    fn init() -> Result<(), String> {
        events_v03::subscribe_v03(EventKindV03::SimAgentTick);
        events_v03::subscribe_v03(EventKindV03::SimAgentMaterialized);
        events_v03::subscribe_v03(EventKindV03::SimAgentDematerialized);

        let h = world_sim::register_sim_agent(&SimAgentSpec {
            agent_key: "merchant-convoy".into(),
            kind: SimAgentKind::Caravan,
            world_id: 0x000DA726,
            pos: Vec3 {
                x: -71680.0,
                y: 2400.0,
                z: 8370.0,
            },
            route: vec![
                Vec3 {
                    x: -71680.0,
                    y: 2600.0,
                    z: 8370.0,
                },
                Vec3 {
                    x: -71680.0,
                    y: 2200.0,
                    z: 8370.0,
                },
            ],
            speed: 80.0,
            stream_in_radius: 1024.0,
            stream_out_radius: 1536.0,
            tick_interval_secs: 0.5,
            faction_id: Some(0x0010_0001),
            actor_form: None,
            payload: b"cargo=medkits".to_vec(),
        })
        .expect("register_sim_agent");

        world_sim::update_sim_agent(
            h,
            Some(Vec3 {
                x: -71675.0,
                y: 2420.0,
                z: 8370.0,
            }),
            None,
            Some(95.0),
            Some(b"cargo=water".as_slice()),
        )
        .expect("update_sim_agent");

        let snap = world_sim::get_sim_agent(h).expect("get_sim_agent");
        assert_eq!(snap.agent_key, "merchant-convoy");
        assert_eq!(snap.payload, b"cargo=water");

        let list = world_sim::list_sim_agents();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].agent_key, "merchant-convoy");

        world_sim::set_reverb_zone(
            "canyon_basin",
            ReverbZoneSpec {
                world_id: 0x000DA726,
                cell_id: None,
                center: Vec3 {
                    x: -71680.0,
                    y: 2048.0,
                    z: 8400.0,
                },
                half_extents: Vec3 {
                    x: 1200.0,
                    y: 1200.0,
                    z: 512.0,
                },
                shape: ReverbZoneShape::Box,
                preset: ReverbPreset::Canyon,
                wet_scale: 1.25,
                occlusion_boost: 0.3,
                priority: 10,
                fade_distance: 256.0,
            },
        )
        .expect("set_reverb_zone");

        let _active = world_sim::get_active_reverb_zone();
        world_sim::clear_reverb_zone("canyon_basin").expect("clear_reverb_zone");
        world_sim::clear_all_reverb_zones().expect("clear_all_reverb_zones");
        world_sim::unregister_sim_agent(h).expect("unregister_sim_agent");
        Ok(())
    }

    fn on_event_v03(event: EventV03) {
        if let EventV03::SimAgentTick(ev)
        | EventV03::SimAgentMaterialized(ev)
        | EventV03::SimAgentDematerialized(ev) = event
        {
            let _ = world_sim::update_sim_agent(
                ev.handle,
                None,
                None,
                None,
                Some(b"acked".as_slice()),
            );
        }
    }
}

export_codemod_v03!(P8Fixture);
