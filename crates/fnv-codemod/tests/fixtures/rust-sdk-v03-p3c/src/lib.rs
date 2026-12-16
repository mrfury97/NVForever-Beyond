// SPDX-License-Identifier: MIT OR Apache-2.0
use nvforever_codemod::types::{Quat as TypesQuat, Transform, Vec3};
use nvforever_codemod::v02::{vfx_render, MeshInstanceSpec, Quat, Rgba};
use nvforever_codemod::v03::{
    render_fx, CodeModV03, HudRttSpec, MaterialOverrideSpec, MaterialTarget,
    RenderCameraSpec,
};
use nvforever_codemod::{export_codemod_v03, log};

struct P3cFixture;


impl CodeModV03 for P3cFixture {
    fn init() -> Result<(), String> {

        let cam = render_fx::create_render_camera(&RenderCameraSpec {
            camera_key: "drone_01".into(),
            pos: Vec3 {
                x: 100.0,
                y: 200.0,
                z: 300.0,
            },
            rot: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            fov_deg: 65.0,
            width: 256,
            height: 256,
            update_hz: 30.0,
        })
        .map_err(|e| e.message)?;
        render_fx::update_render_camera(
            cam,
            Vec3 {
                x: 110.0,
                y: 210.0,
                z: 310.0,
            },
            Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            70.0,
            true,
        )
        .map_err(|e| e.message)?;

        let _hud = render_fx::bind_render_camera_to_hud(
            cam,
            &HudRttSpec {
                x: 0.72,
                y: 0.04,
                w: 0.24,
                h: 0.24,
                border_color: Some(Rgba {
                    r: 0.2,
                    g: 0.95,
                    b: 0.45,
                    a: 1.0,
                }),
                border_width: 2.0,
                z_order: 10,
                label: Some("CCTV-01".into()),
            },
        )
        .map_err(|e| e.message)?;

        let mesh = vfx_render::spawn_mesh_instance(&MeshInstanceSpec {
            asset: "procedural:box".into(),
            transform: Transform {
                translation: Vec3 {
                    x: 10.0,
                    y: 20.0,
                    z: 30.0,
                },
                rotation: TypesQuat {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 1.0,
                },
                scale: 1.0,
            },
            tint: None,
            visible: true,
        })
        .map_err(|e| e.message)?;

        render_fx::bind_render_camera_to_mesh(cam, mesh, Some("Screen"))
            .map_err(|e| e.message)?;

        render_fx::set_material_override_layer(
            "tmp_wet",
            MaterialOverrideSpec {
                target: MaterialTarget::GlobalWetness,
                roughness_scale: Some(0.5),
                metallic_override: None,
                wetness: Some(0.75),
                snow_amount: None,
                emissive_color: None,
                emissive_pulse_hz: None,
                hologram_dissolve: None,
            },
        )
        .map_err(|e| e.message)?;

        render_fx::set_material_override_layer(
            "holo_prop",
            MaterialOverrideSpec {
                target: MaterialTarget::MeshHandle(mesh),
                roughness_scale: Some(0.3),
                metallic_override: Some(0.2),
                wetness: None,
                snow_amount: None,
                emissive_color: Some(Rgba {
                    r: 0.1,
                    g: 0.9,
                    b: 1.0,
                    a: 1.0,
                }),
                emissive_pulse_hz: Some(2.0),
                hologram_dissolve: Some(0.5),
            },
        )
        .map_err(|e| e.message)?;

        render_fx::clear_material_override_layer("tmp_wet").map_err(|e| e.message)?;


        let tmp_cam = render_fx::create_render_camera(&RenderCameraSpec {
            camera_key: "tmp_cam".into(),
            pos: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            rot: Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0,
            },
            fov_deg: 60.0,
            width: 128,
            height: 128,
            update_hz: 15.0,
        })
        .map_err(|e| e.message)?;
        render_fx::destroy_render_camera(tmp_cam).map_err(|e| e.message)?;

        log::write(log::Level::Info, "p3c_init_ok");
        Ok(())
    }
}

export_codemod_v03!(P3cFixture);
