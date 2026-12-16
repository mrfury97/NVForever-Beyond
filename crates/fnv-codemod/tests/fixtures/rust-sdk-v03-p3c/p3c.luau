function on_init()
    local cam, cerr = render_fx.create_render_camera({
        camera_key = "drone_01",
        pos = { x = 100.0, y = 200.0, z = 300.0 },
        rot = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
        fov_deg = 65.0,
        width = 256,
        height = 256,
        update_hz = 30.0,
    })
    assert(cam ~= nil, cerr and cerr.message or "create_render_camera failed")
    assert(render_fx.update_render_camera(
        cam,
        { x = 110.0, y = 210.0, z = 310.0 },
        { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
        70.0,
        true
    ))

    local hud, herr = render_fx.bind_render_camera_to_hud(cam, {
        x = 0.72,
        y = 0.04,
        w = 0.24,
        h = 0.24,
        border_color = { r = 0.2, g = 0.95, b = 0.45, a = 1.0 },
        border_width = 2.0,
        z_order = 10,
        label = "CCTV-01",
    })
    assert(hud ~= nil, herr and herr.message or "bind_render_camera_to_hud failed")

    local mesh, merr = vfx.spawn_mesh_instance({
        asset = "procedural:box",
        transform = {
            translation = { x = 10.0, y = 20.0, z = 30.0 },
            rotation = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
            scale = 1.0,
        },
        visible = true,
    })
    assert(mesh ~= nil, merr and merr.message or "spawn_mesh_instance failed")

    assert(render_fx.bind_render_camera_to_mesh(cam, mesh, "Screen"))

    assert(render_fx.set_material_override_layer("tmp_wet", {
        target = { kind = "global-wetness" },
        roughness_scale = 0.5,
        wetness = 0.75,
    }))
    assert(render_fx.set_material_override_layer("holo_prop", {
        target = { kind = "mesh-handle", handle = mesh },
        roughness_scale = 0.3,
        metallic_override = 0.2,
        emissive_color = { r = 0.1, g = 0.9, b = 1.0, a = 1.0 },
        emissive_pulse_hz = 2.0,
        hologram_dissolve = 0.5,
    }))
    assert(render_fx.clear_material_override_layer("tmp_wet"))

    local tmp_cam = assert(render_fx.create_render_camera({
        camera_key = "tmp_cam",
        pos = { x = 0.0, y = 0.0, z = 0.0 },
        rot = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
        fov_deg = 60.0,
        width = 128,
        height = 128,
        update_hz = 15.0,
    }))
    assert(render_fx.destroy_render_camera(tmp_cam))

    log.info("p3c_init_ok")
end
