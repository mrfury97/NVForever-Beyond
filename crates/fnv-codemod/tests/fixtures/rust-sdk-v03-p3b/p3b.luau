function on_init()
    events_v03.subscribe("portal-traversed")

    local cell, err = world_builder.define_interior_cell({
        cell_key = "bunker_01",
        name = "Vault Bunker",
        bounds_min = { x = -512, y = -512, z = -64 },
        bounds_max = { x = 512, y = 512, z = 384 },
        ambient_color = { r = 0.25, g = 0.35, b = 0.45, a = 1.0 },
        ambient_intensity = 1.2,
        fog_color = { r = 0.06, g = 0.09, b = 0.12, a = 1.0 },
        fog_near = 128,
        fog_far = 1024,
        ambient_audio = "assets/bunker_hum.ogg",
        default_spawn = { pos = { x = 0, y = 0, z = 4 }, yaw = 90 },
        shell_asset = "assets/bunker_room.glb",
        allow_fast_travel = false,
    })
    assert(cell ~= nil, err and err.message or "define_interior_cell failed")

    local enter, eerr = world_builder.register_door_portal({
        portal_key = "bunker_enter",
        src_cell = nil,
        src_pos = { x = 100, y = 200, z = 10 },
        src_radius = 96,
        src_ref = nil,
        dst_cell = "bunker_01",
        dst_pos = { x = 0, y = 0, z = 4 },
        dst_yaw = 90,
        prompt_text = "Enter Vault Bunker",
        visual_asset = "assets/bunker_hatch.glb",
    })
    assert(enter ~= nil, eerr and eerr.message or "register_door_portal enter failed")

    local exit_p, xerr = world_builder.register_door_portal({
        portal_key = "bunker_exit",
        src_cell = "bunker_01",
        src_pos = { x = 0, y = -120, z = 4 },
        src_radius = 80,
        src_ref = nil,
        dst_cell = nil,
        dst_pos = { x = 100, y = 160, z = 10 },
        dst_yaw = 0,
        prompt_text = "Exit to Mojave",
        visual_asset = nil,
    })
    assert(exit_p ~= nil, xerr and xerr.message or "register_door_portal exit failed")

    local nav, nerr = world_builder.bake_navmesh_region({
        region_key = "bunker_floor",
        cell = "bunker_01",
        bounds_min = { x = -256, y = -256, z = -16 },
        bounds_max = { x = 256, y = 256, z = 128 },
        surfaces = {
            {
                p0 = { x = -200, y = -200, z = 0 },
                p1 = { x = 200, y = -200, z = 0 },
                p2 = { x = 200, y = 200, z = 0 },
                p3 = { x = -200, y = 200, z = 0 },
            },
        },
    })
    assert(nav ~= nil, nerr and nerr.message or "bake_navmesh_region failed")
    assert(world_builder.clear_navmesh_region(nav))

    local nav2, nerr2 = world_builder.bake_navmesh_region({
        region_key = "bunker_floor_v2",
        cell = "bunker_01",
        bounds_min = { x = -256, y = -256, z = -16 },
        bounds_max = { x = 256, y = 256, z = 128 },
        surfaces = {
            {
                p0 = { x = -200, y = -200, z = 0 },
                p1 = { x = 200, y = -200, z = 0 },
                p2 = { x = 200, y = 200, z = 0 },
                p3 = { x = -200, y = 200, z = 0 },
            },
        },
    })
    assert(nav2 ~= nil, nerr2 and nerr2.message or "bake_navmesh_region v2 failed")

    assert(world_builder.set_terrain_sculpt_layer("pad", {
        brush = "flatten",
        center = { x = 100, y = 200, z = 10 },
        radius = 256,
        delta_height = 0,
        falloff = 0.4,
        splat_color = { r = 0.52, g = 0.53, b = 0.50, a = 1.0 },
    }))
    assert(world_builder.set_terrain_sculpt_layer("tmp_mound", {
        brush = "raise",
        center = { x = 300, y = 200, z = 10 },
        radius = 128,
        delta_height = 32,
        falloff = 0.5,
        splat_color = nil,
    }))
    assert(world_builder.clear_terrain_sculpt_layer("tmp_mound"))

    assert(world_builder.teleport_to_interior("bunker_01", nil, nil))
    assert(world_builder.exit_interior())
end

function on_event_v03(ev)
    if ev.kind == "portal-traversed" then
        local dst = ev.dst_cell or "exterior"
        log.info("ev3:portal:actor=" .. tostring(ev.actor) .. ":dst=" .. dst)
    end
end
