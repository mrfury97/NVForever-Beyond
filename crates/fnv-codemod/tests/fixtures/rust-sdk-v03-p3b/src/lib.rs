use nvforever_codemod::types::Vec3;
use nvforever_codemod::v02::Rgba;
use nvforever_codemod::v03::{
    events_v03, world_builder, CodeModV03, DoorPortalSpec, EventKindV03, EventV03,
    InteriorCellSpec, NavmeshQuad, NavmeshRegionSpec, SpawnPoint, TerrainBrushKind,
    TerrainSculptSpec,
};
use nvforever_codemod::{export_codemod_v03, log};

struct P3bFixture;

impl CodeModV03 for P3bFixture {
    fn init() -> Result<(), String> {
        events_v03::subscribe_v03(EventKindV03::PortalTraversed);

        let _cell = world_builder::define_interior_cell(&InteriorCellSpec {
            cell_key: "bunker_01".into(),
            name: "Vault Bunker".into(),
            bounds_min: Vec3 { x: -512.0, y: -512.0, z: -64.0 },
            bounds_max: Vec3 { x: 512.0, y: 512.0, z: 384.0 },
            ambient_color: Rgba { r: 0.25, g: 0.35, b: 0.45, a: 1.0 },
            ambient_intensity: 1.2,
            fog_color: Rgba { r: 0.06, g: 0.09, b: 0.12, a: 1.0 },
            fog_near: 128.0,
            fog_far: 1024.0,
            ambient_audio: Some("assets/bunker_hum.ogg".into()),
            default_spawn: SpawnPoint {
                pos: Vec3 { x: 0.0, y: 0.0, z: 4.0 },
                yaw: 90.0,
            },
            shell_asset: Some("assets/bunker_room.glb".into()),
            allow_fast_travel: false,
        })
        .map_err(|e| e.message)?;

        let _enter = world_builder::register_door_portal(&DoorPortalSpec {
            portal_key: "bunker_enter".into(),
            src_cell: None,
            src_pos: Vec3 { x: 100.0, y: 200.0, z: 10.0 },
            src_radius: 96.0,
            src_ref: None,
            dst_cell: Some("bunker_01".into()),
            dst_pos: Vec3 { x: 0.0, y: 0.0, z: 4.0 },
            dst_yaw: 90.0,
            prompt_text: "Enter Vault Bunker".into(),
            visual_asset: Some("assets/bunker_hatch.glb".into()),
        })
        .map_err(|e| e.message)?;

        let _exit = world_builder::register_door_portal(&DoorPortalSpec {
            portal_key: "bunker_exit".into(),
            src_cell: Some("bunker_01".into()),
            src_pos: Vec3 { x: 0.0, y: -120.0, z: 4.0 },
            src_radius: 80.0,
            src_ref: None,
            dst_cell: None,
            dst_pos: Vec3 { x: 100.0, y: 160.0, z: 10.0 },
            dst_yaw: 0.0,
            prompt_text: "Exit to Mojave".into(),
            visual_asset: None,
        })
        .map_err(|e| e.message)?;

        let nav = world_builder::bake_navmesh_region(&NavmeshRegionSpec {
            region_key: "bunker_floor".into(),
            cell: Some("bunker_01".into()),
            bounds_min: Vec3 { x: -256.0, y: -256.0, z: -16.0 },
            bounds_max: Vec3 { x: 256.0, y: 256.0, z: 128.0 },
            surfaces: vec![NavmeshQuad {
                p0: Vec3 { x: -200.0, y: -200.0, z: 0.0 },
                p1: Vec3 { x: 200.0, y: -200.0, z: 0.0 },
                p2: Vec3 { x: 200.0, y: 200.0, z: 0.0 },
                p3: Vec3 { x: -200.0, y: 200.0, z: 0.0 },
            }],
        })
        .map_err(|e| e.message)?;

        world_builder::clear_navmesh_region(nav).map_err(|e| e.message)?;

        let _nav2 = world_builder::bake_navmesh_region(&NavmeshRegionSpec {
            region_key: "bunker_floor_v2".into(),
            cell: Some("bunker_01".into()),
            bounds_min: Vec3 { x: -256.0, y: -256.0, z: -16.0 },
            bounds_max: Vec3 { x: 256.0, y: 256.0, z: 128.0 },
            surfaces: vec![NavmeshQuad {
                p0: Vec3 { x: -200.0, y: -200.0, z: 0.0 },
                p1: Vec3 { x: 200.0, y: -200.0, z: 0.0 },
                p2: Vec3 { x: 200.0, y: 200.0, z: 0.0 },
                p3: Vec3 { x: -200.0, y: 200.0, z: 0.0 },
            }],
        })
        .map_err(|e| e.message)?;

        world_builder::set_terrain_sculpt_layer(
            "pad",
            TerrainSculptSpec {
                brush: TerrainBrushKind::Flatten,
                center: Vec3 { x: 100.0, y: 200.0, z: 10.0 },
                radius: 256.0,
                delta_height: 0.0,
                falloff: 0.4,
                splat_color: Some(Rgba { r: 0.52, g: 0.53, b: 0.50, a: 1.0 }),
            },
        )
        .map_err(|e| e.message)?;

        world_builder::set_terrain_sculpt_layer(
            "tmp_mound",
            TerrainSculptSpec {
                brush: TerrainBrushKind::Raise,
                center: Vec3 { x: 300.0, y: 200.0, z: 10.0 },
                radius: 128.0,
                delta_height: 32.0,
                falloff: 0.5,
                splat_color: None,
            },
        )
        .map_err(|e| e.message)?;
        world_builder::clear_terrain_sculpt_layer("tmp_mound").map_err(|e| e.message)?;

        world_builder::teleport_to_interior("bunker_01", None, None).map_err(|e| e.message)?;
        world_builder::exit_interior().map_err(|e| e.message)?;
        Ok(())
    }

    fn on_event_v03(event: EventV03) {
        if let EventV03::PortalTraversed(info) = event {
            let dst = info.dst_cell.as_deref().unwrap_or("exterior");
            log::write(
                log::Level::Info,
                &format!("ev3:portal:actor={}:dst={dst}", info.actor),
            );
        }
    }
}

export_codemod_v03!(P3bFixture);
