-- SPDX-License-Identifier: MIT OR Apache-2.0
-- API 0.2 Phase 2B Luau guest for 2-way parity tests (`Rust == Luau`).

local ids = {}
local tether_h = nil
local grab_h = nil
local anim_h = nil

local function err_code(ok, err)
    if ok ~= nil then
        return "ok"
    end
    return "err:" .. err.code
end

local function layer(name)
    return { name = name, priority = 10, weight = 1.0, mode = "override" }
end

local function v3(x, y, z)
    return { x = x, y = y, z = z }
end

function on_init()
    ids.run_all = script.register_function("P2b_RunAll", {}, "text")
    ids.bad = script.register_function("P2b_BadInputs", {}, "text")
    ids.clear = script.register_function("P2b_ClearAndReset", {}, "text")
    ids.trap = script.register_function("P2b_TrapAfterAlloc", {}, "int")
    ids.perm = script.register_function("P2b_ProbePerm", {
        { name = "which", kind = "text", optional = false },
    }, "text")
end

function on_call(id, args, _ctx)
    if id == ids.run_all then
        local vel = assert(physics.get_velocity(0x14))
        assert(physics.set_velocity(0x14, v3(120.0, 0.0, 240.0)))
        assert(physics.add_impulse(0x14, v3(0.0, 50.0, 100.0)))
        assert(physics.set_gravity_scale(layer("low-grav"), 0x14, 0.5))
        assert(physics.set_air_control(layer("air-ctrl"), 2.0))
        assert(physics.set_speed_multiplier(layer("sprint"), 0x14, 1.5))
        assert(physics.set_friction_scale(layer("ice"), 0x14, 0.2))
        assert(physics.set_air_drag(layer("glide"), 0x14, 0.4, 0.8))
        assert(physics.set_time_scale(layer("sandy"), 0.25, 0.9))

        local sweep, sweep_err = physics.sweep_capsule(v3(0.0, 0.0, 64.0), v3(0.0, 200.0, 64.0), 16.0, 128.0)
        assert(sweep_err == nil)
        local ledge, ledge_err = physics.find_ledge(v3(0.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), 120.0, 80.0)
        assert(ledge_err == nil)
        local ginfo = assert(physics.ground_info(0x14))

        tether_h = assert(physics.attach_tether(0x14, v3(100.0, 200.0, 600.0), 400.0, 60.0, 4.0, "pendulum"))
        assert(physics.update_tether(tether_h, v3(110.0, 210.0, 620.0), 380.0))

        local rad_count = assert(physics.apply_radial_impulse(v3(10.0, 20.0, 30.0), 500.0, 800.0, "quadratic", 200.0, true))
        assert(physics.set_ragdoll(0x1234, true))

        grab_h = assert(physics.grab_ref(0x5678, v3(0.0, 100.0, 80.0), 50.0, 8.0))
        assert(physics.update_grab(grab_h, v3(10.0, 120.0, 90.0)))

        assert(input.register_action("grapple_swing", "KeyE"))
        local pressed = input.is_pressed("grapple_swing")
        local jpress = input.just_pressed("grapple_swing")
        local jrel = input.just_released("grapple_swing")
        local ax = input.axis("move-y")
        assert(input.consume_control("jump"))

        assert(camera.set_layer(layer("swing"), {
            fov_offset = 12.0,
            roll_deg = 8.0,
            local_offset = v3(0.0, -30.0, 10.0),
            lock_player_movement = false,
        }))

        anim_h = assert(anim.play(0x14, "assets/anims/swing.kf", 1, 0.2, 1.0, true))
        assert(anim.attach_prop_to_bone(0x14, "Bip01 R Hand", "procedural:box", {
            translation = v3(0.0, 2.0, 0.0),
            rotation = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
            scale = 1.0,
        }))

        local actors = assert(spatial.actors_in_radius(v3(0.0, 0.0, 0.0), 1000.0, 16))
        local refs = assert(spatial.refs_in_radius(v3(0.0, 0.0, 0.0), 1000.0, { "WEAP" }, 16))
        local path = assert(spatial.find_navmesh_path(v3(0.0, 0.0, 0.0), v3(100.0, 0.0, 0.0)))
        local terrain_z = spatial.sample_terrain_height(10.0, 20.0) or -1.0
        local biome = spatial.get_biome(v3(10.0, 20.0, 30.0)) or ""
        local ray, ray_err = spatial.raycast(v3(0.0, 0.0, 100.0), v3(0.0, 500.0, 400.0))
        assert(ray_err == nil)

        assert(events_v02.subscribe("jump"))
        assert(events_v02.subscribe("input-action"))

        return string.format(
            "vel=%.0f,%.0f,%.0f;sweep=%s;ledge=%s;ground=%s;rad=%d;in=%s,%s,%s,%.1f;sp=%d,%d,%d,%.0f,%s,%s",
            vel.x,
            vel.y,
            vel.z,
            tostring(sweep ~= nil),
            tostring(ledge ~= nil),
            tostring(ginfo.grounded),
            rad_count,
            tostring(pressed),
            tostring(jpress),
            tostring(jrel),
            ax,
            #actors,
            #refs,
            #path,
            terrain_z,
            biome,
            tostring(ray ~= nil)
        )
    elseif id == ids.bad then
        local parts = {
            err_code(physics.set_velocity(0x14, v3(6000.0, 0.0, 0.0))),
            err_code(physics.set_time_scale(layer("t"), 0.01, 1.0)),
            err_code(physics.sweep_capsule(v3(0.0, 0.0, 0.0), v3(0.0, 100.0, 0.0), 600.0, 128.0)),
            err_code(physics.find_ledge(v3(0.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), 1500.0, 80.0)),
            err_code(camera.set_layer(layer("c"), { fov_offset = 90.0 })),
            err_code(anim.play(0x14, "../escape.kf", 0, 0.1, 1.0, false)),
            err_code(spatial.refs_in_radius(v3(0.0, 0.0, 0.0), 100.0, { "TOOLONG" }, 10)),
        }
        return table.concat(parts, "|")
    elseif id == ids.clear then
        local cleared = assert(camera.clear_layer("swing"))
        assert(camera.set_layer(layer("swing"), { fov_offset = 6.0 }))
        if tether_h ~= nil then
            assert(physics.detach_tether(tether_h))
            tether_h = nil
        end
        if grab_h ~= nil then
            assert(physics.release_grab(grab_h, v3(0.0, 300.0, 100.0)))
            grab_h = nil
        end
        if anim_h ~= nil then
            assert(anim.stop(anim_h, 0.25))
            anim_h = nil
        end
        assert(events_v02.unsubscribe("jump"))
        return "cleared=" .. tostring(cleared)
    elseif id == ids.trap then
        physics.attach_tether(0x14, v3(0.0, 0.0, 500.0), 300.0, 50.0, 4.0, "spring")
        camera.set_layer(layer("trap-cam"), { roll_deg = 15.0 })
        while true do
        end
    elseif id == ids.perm then
        local which = args[1]
        if which == "physics" then
            return err_code(physics.set_velocity(0x14, v3(1.0, 0.0, 0.0)))
        elseif which == "input" then
            return err_code(input.consume_control("jump"))
        elseif which == "anim" then
            return err_code(anim.play(0x14, "assets/anims/a.kf", 0, 0.1, 1.0, false))
        elseif which == "spatial" then
            return err_code(spatial.actors_in_radius(v3(0.0, 0.0, 0.0), 100.0, 4))
        elseif which == "events" then
            return err_code(events_v02.subscribe("jump"))
        end
        return "unknown"
    end
    return nil
end

function on_event_v02(kind, data)
    local summary = "other"
    if kind == "jump" then
        summary = string.format("jump:%d:%.0f", data.actor, data.feet.z)
    elseif kind == "input-action" then
        summary = string.format("input:%s:%s", data.name, tostring(data.pressed))
    end
    storage.set("event_v02", summary)
end

function on_shutdown()
    local ok, err = camera.set_layer(layer("shutdown-cam"), { fov_offset = 5.0 })
    storage.set("shutdown_guard", err_code(ok, err))
end
