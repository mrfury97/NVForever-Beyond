-- Zero-ESP Mojave Desert Buggy showcase for Code Mods 0.2 Phase 2D.
-- Demonstrates unified rigid-body 4-wheel suspension, articulated multi-node .glb
-- wheels & steering wheel, dynamic headlights, live RPM audio, additive tire dust,
-- 2D HUD speedometer/RPM bar, vehicle trunk storage, chase camera, and clean reload.

local PLAYER = 0x14
local buggy = nil
local mounted = false
local demo_drive = false
local headlight_l = nil
local headlight_r = nil
local dust_emitter = nil
local engine_sound = nil
local hud_bg = nil
local hud_title = nil
local hud_speed = nil
local hud_rpm_bar = nil
local hud_hint = nil
local last_steer = 0.0
local spawned = false

local fn_drive_demo = nil
local fn_enter = nil
local fn_exit = nil
local fn_trunk = nil
local fn_spawn = nil

local function quat_mul(a, b)
    return {
        x = a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        y = a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        z = a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        w = a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    }
end

local function quat_axis_angle(ax, ay, az, angle)
    local half = angle * 0.5
    local s = math.sin(half)
    return { x = ax * s, y = ay * s, z = az * s, w = math.cos(half) }
end

local function rotate_vec(q, vx, vy, vz)
    local tx = 2.0 * (q.y * vz - q.z * vy)
    local ty = 2.0 * (q.z * vx - q.x * vz)
    local tz = 2.0 * (q.x * vy - q.y * vx)
    return {
        x = vx + q.w * tx + (q.y * tz - q.z * ty),
        y = vy + q.w * ty + (q.z * tx - q.x * tz),
        z = vz + q.w * tz + (q.x * ty - q.y * tx),
    }
end

local function clear_hud()
    if hud_bg ~= nil then mod_scope.release_handle(hud_bg); hud_bg = nil end
    if hud_title ~= nil then mod_scope.release_handle(hud_title); hud_title = nil end
    if hud_speed ~= nil then mod_scope.release_handle(hud_speed); hud_speed = nil end
    if hud_rpm_bar ~= nil then mod_scope.release_handle(hud_rpm_bar); hud_rpm_bar = nil end
    if hud_hint ~= nil then mod_scope.release_handle(hud_hint); hud_hint = nil end
end

local function update_hud(speed_kmh, rpm)
    if not mounted then
        clear_hud()
        return
    end
    local rpm_norm = math.max(0.0, math.min(1.0, (rpm - 700.0) / 5300.0))
    local spd_txt = string.format("%02d KM/H  |  %d RPM", math.floor(speed_kmh + 0.5), math.floor(rpm))
    if hud_bg == nil then
        hud_bg = hud_overlay.draw_rect({
            x = 0.03, y = 0.65, w = 0.32, h = 0.165,
            fill = { r = 0.06, g = 0.07, b = 0.08, a = 0.84 },
            border_color = { r = 0.96, g = 0.72, b = 0.18, a = 0.95 },
            border_width = 2.0,
            z_order = 10,
        })
        hud_title = hud_overlay.draw_text({
            x = 0.045, y = 0.668, text = "MOJAVE DESERT BUGGY",
            font_size = 18.0, color = { r = 0.98, g = 0.78, b = 0.24, a = 1.0 },
            shadow = true, z_order = 12,
        })
        hud_speed = hud_overlay.draw_text({
            x = 0.045, y = 0.706, text = spd_txt,
            font_size = 22.0, color = { r = 0.98, g = 0.98, b = 0.96, a = 1.0 },
            shadow = true, z_order = 12,
        })
        hud_rpm_bar = hud_overlay.draw_bar({
            x = 0.045, y = 0.752, w = 0.285, h = 0.020,
            value = rpm_norm,
            fill = { r = 0.98, g = 0.58 - rpm_norm * 0.35, b = 0.14, a = 0.95 },
            bg = { r = 0.18, g = 0.18, b = 0.20, a = 0.85 },
            border_color = { r = 0.85, g = 0.65, b = 0.20, a = 0.90 },
            z_order = 12,
        })
        hud_hint = hud_overlay.draw_text({
            x = 0.045, y = 0.782, text = "[W/S] Drive  [A/D] Steer  [E] Exit  [T] Trunk",
            font_size = 12.5, color = { r = 0.84, g = 0.88, b = 0.90, a = 0.94 },
            shadow = true, z_order = 12,
        })
    else
        hud_overlay.update_text(hud_speed, {
            x = 0.045, y = 0.706, text = spd_txt,
            font_size = 22.0, color = { r = 0.98, g = 0.98, b = 0.96, a = 1.0 },
            shadow = true, z_order = 12,
        })
        hud_overlay.update_bar(hud_rpm_bar, {
            x = 0.045, y = 0.752, w = 0.285, h = 0.020,
            value = rpm_norm,
            fill = { r = 0.98, g = 0.58 - rpm_norm * 0.35, b = 0.14, a = 0.95 },
            bg = { r = 0.18, g = 0.18, b = 0.20, a = 0.85 },
            border_color = { r = 0.85, g = 0.65, b = 0.20, a = 0.90 },
            z_order = 12,
        })
    end
end

local function spawn_buggy_near_player()
    if spawned then return end
    -- Place cleanly in front of the Goodsprings showcase camera (~heading 35 deg: fwd=(0.574, 0.819)).
    local base_x, base_y, fallback_z = -68250.0, 5020.0, 8560.0
    local bx = base_x + 0.574 * 285.0
    local by = base_y + 0.819 * 285.0
    local ground_z = spatial.sample_terrain_height(bx, by)
    local bz = (ground_z ~= nil and (ground_z + 44.0)) or (fallback_z + 44.0)
    -- Yaw so the 3/4 silhouette faces the open Goodsprings road toward the water tower.
    local rot = quat_axis_angle(0.0, 0.0, 1.0, 0.55)
    local h, err = vehicles.spawn_vehicle("mojave-buggy", { x = bx, y = by, z = bz }, rot)
    if h == nil then
        log.warn("wasteland-buggy: spawn failed: " .. tostring(err and err.message or "unknown"))
        return
    end
    buggy = h
    spawned = true

    -- Warm headlights & additive tire dust emitter (daylight-balanced intensity).
    headlight_l = vfx.spawn_dynamic_light({
        kind = "point",
        anchor = { world = { x = bx, y = by, z = bz + 20.0 } },
        color = { r = 1.0, g = 0.88, b = 0.62 },
        intensity = 120.0,
        radius = 220.0,
        casts_shadows = false,
    })
    headlight_r = vfx.spawn_dynamic_light({
        kind = "point",
        anchor = { world = { x = bx, y = by, z = bz + 20.0 } },
        color = { r = 1.0, g = 0.88, b = 0.62 },
        intensity = 120.0,
        radius = 220.0,
        casts_shadows = false,
    })
    dust_emitter = vfx.spawn_particle_emitter({
        anchor = { world = { x = bx, y = by, z = bz - 24.0 } },
        rate = 0.0,
        lifetime = 0.9,
        size_start = 10.0,
        size_end = 34.0,
        velocity = { x = 0.0, y = 0.0, z = 24.0 },
        gravity = -12.0,
        color_start = { r = 0.82, g = 0.68, b = 0.48 },
        color_end = { r = 0.62, g = 0.50, b = 0.36 },
        alpha = 0.45,
        additive = true,
        emit_radius = 22.0,
    })
    engine_sound = audio.play_sound_3d(
        { asset = "assets/audio/engine_hum.wav" },
        { x = bx, y = by, z = bz },
        0.35, 0.85, 120.0, 1400.0
    )
    ui.show_message("Mojave Desert Buggy parked nearby! Press [E] to drive or [T] for trunk.")
    log.info("wasteland-buggy: spawned mojave-buggy in Goodsprings")
end

local function toggle_mount()
    if buggy == nil then return end
    if not mounted then
        local ok = vehicles.mount_actor(buggy, 0, PLAYER)
        if ok then
            mounted = true
            ui.show_message("Entered Mojave Desert Buggy (WASD to drive, [E] to exit)")
            log.info("wasteland-buggy: player mounted driver seat")
        end
    else
        mounted = false
        demo_drive = false
        vehicles.set_controls(buggy, { throttle = 0.0, steer = 0.0, brake = 1.0, handbrake = true })
        vehicles.dismount_actor(buggy, PLAYER)
        camera.clear_layer("buggy-chase")
        clear_hud()
        ui.show_message("Exited Mojave Desert Buggy")
        log.info("wasteland-buggy: player dismounted")
    end
end

function on_init()
    local function mk_wheel(x, y, steerable, driven)
        return {
            mount = { x = x, y = y, z = -18.0 },
            radius = 22.0,
            travel = 26.0,
            stiffness = 38000.0,
            damping = 4200.0,
            steerable = steerable,
            driven = driven,
            max_steer_rad = 0.55,
            grip = 2.2,
        }
    end
    assert(vehicles.define_vehicle({
        vehicle_key = "mojave-buggy",
        name = "Mojave Desert Buggy",
        asset = "assets/mojave_buggy.glb",
        drive_kind = "wheeled",
        mass = 920.0,
        half_extents = { x = 42.0, y = 84.0, z = 14.0 },
        com_offset = { x = 0.0, y = 0.0, z = -10.0 },
        wheels = {
            mk_wheel(-46.0, 72.0, true, true),
            mk_wheel(46.0, 72.0, true, true),
            mk_wheel(-46.0, -68.0, false, true),
            mk_wheel(46.0, -68.0, false, true),
        },
        seats = {
            { role = "driver", local_pos = { x = -16.0, y = -6.0, z = 16.0 }, exit_offset = { x = -98.0, y = 0.0, z = 28.0 } },
            { role = "passenger", local_pos = { x = 16.0, y = -6.0, z = 16.0 }, exit_offset = { x = 98.0, y = 0.0, z = 28.0 } },
        },
        trunk_capacity = 300.0,
        tuning = {
            engine_force = 36000.0,
            brake_force = 28000.0,
            max_speed_units = 1600.0,
            anti_roll = 5200.0,
            linear_drag = 0.12,
            angular_drag = 1.8,
        },
    }))

    events_v02.subscribe("movement-tick")
    events_v02.subscribe("vehicle-impact")
    events_v02.subscribe("input-action")
    input.register_action("buggy.spawn", "KeyB")
    input.register_action("buggy.enter", "KeyE")
    input.register_action("buggy.trunk", "KeyT")
    input.register_action("buggy.handbrake", "Space")
    fn_drive_demo = script.register_function("Buggy_DriveDemo", {}, "int")
    fn_enter = script.register_function("Buggy_Enter", {}, "int")
    fn_exit = script.register_function("Buggy_Exit", {}, "int")
    fn_trunk = script.register_function("Buggy_Trunk", {}, "int")
    fn_spawn = script.register_function("Buggy_Spawn", {}, "int")
    log.info("wasteland-buggy: initialized (Phase 2D Zero-ESP vehicle ready)")
end

function on_call(id, args, ctx)
    if id == fn_drive_demo then
        spawn_buggy_near_player()
        if buggy ~= nil and not mounted then
            toggle_mount()
        end
        demo_drive = true
        return 1
    elseif id == fn_enter then
        spawn_buggy_near_player()
        if buggy ~= nil and not mounted then toggle_mount() end
        return 1
    elseif id == fn_exit then
        if mounted then toggle_mount() end
        return 1
    elseif id == fn_trunk then
        if buggy ~= nil then vehicles.open_vehicle_trunk(buggy) end
        return 1
    elseif id == fn_spawn then
        spawn_buggy_near_player()
        return 1
    end
    return 0
end

local function tick_buggy()
    if buggy == nil then return end

    local st = vehicles.get_vehicle_state(buggy)
    if st == nil then return end

    -- Driving controls when mounted.
    local steer_in = 0.0
    if mounted then
        local throttle = 0.0
        local brake = 0.0
        local handbrake = input.is_pressed("buggy.handbrake") or false
        if demo_drive then
            throttle = 1.0
            steer_in = -0.05
        else
            local move_y = input.axis("move-y") or 0.0
            steer_in = input.axis("move-x") or 0.0
            if move_y >= 0.0 then
                throttle = move_y
            else
                if st.speed_kmh > 3.0 then
                    brake = -move_y
                else
                    throttle = move_y * 0.65
                end
            end
        end
        vehicles.set_controls(buggy, {
            throttle = throttle,
            steer = steer_in,
            brake = brake,
            handbrake = handbrake,
        })
        last_steer = steer_in

        -- Smooth chase camera trailing behind & above the buggy.
        local back = rotate_vec(st.rot, 0.0, -310.0, 128.0)
        local aim = rotate_vec(st.rot, 0.0, 120.0, 32.0)
        camera.set_layer(
            { name = "buggy-chase", priority = 50, weight = 1.0, mode = "override" },
            {
                override_pos = { x = st.pos.x + back.x, y = st.pos.y + back.y, z = st.pos.z + back.z },
                look_at = { x = st.pos.x + aim.x, y = st.pos.y + aim.y, z = st.pos.z + aim.z },
                fov_offset = math.min(14.0, st.speed_kmh * 0.25),
            }
        )
    else
        last_steer = last_steer * 0.85
    end

    -- Articulated multi-node .glb wheels & steering wheel!
    local names = { "wheel_fl", "wheel_fr", "wheel_rl", "wheel_rr" }
    for i = 1, 4 do
        local w = st.wheels[i]
        local dz = (w ~= nil and (w.travel - 10.0)) or 0.0
        local spin = (w ~= nil and w.spin_rad) or 0.0
        local q_spin = quat_axis_angle(1.0, 0.0, 0.0, -spin)
        local q_rot = q_spin
        if i <= 2 then
            local q_steer = quat_axis_angle(0.0, 0.0, 1.0, -last_steer * 0.55)
            q_rot = quat_mul(q_steer, q_spin)
        end
        vehicles.set_part_transform(buggy, names[i], { x = 0.0, y = 0.0, z = dz }, q_rot, { x = 1.0, y = 1.0, z = 1.0 })
    end
    vehicles.set_part_transform(
        buggy,
        "steering_wheel",
        { x = 0.0, y = 0.0, z = 0.0 },
        quat_axis_angle(0.0, 1.0, 0.0, last_steer * 1.4),
        { x = 1.0, y = 1.0, z = 1.0 }
    )

    -- Update dynamic headlights, tire dust emitter, and live RPM engine audio.
    if headlight_l ~= nil then
        local hl = rotate_vec(st.rot, -26.0, 118.0, 16.0)
        vfx.update_light(headlight_l, {
            kind = "point",
            anchor = { world = { x = st.pos.x + hl.x, y = st.pos.y + hl.y, z = st.pos.z + hl.z } },
            color = { r = 1.0, g = 0.88, b = 0.62 },
            intensity = 120.0,
            radius = 220.0,
            casts_shadows = false,
        })
    end
    if headlight_r ~= nil then
        local hr = rotate_vec(st.rot, 26.0, 118.0, 16.0)
        vfx.update_light(headlight_r, {
            kind = "point",
            anchor = { world = { x = st.pos.x + hr.x, y = st.pos.y + hr.y, z = st.pos.z + hr.z } },
            color = { r = 1.0, g = 0.88, b = 0.62 },
            intensity = 120.0,
            radius = 220.0,
            casts_shadows = false,
        })
    end
    if dust_emitter ~= nil then
        local rear = rotate_vec(st.rot, 0.0, -82.0, -24.0)
        local dust_rate = (st.speed_kmh > 4.0) and math.min(60.0, st.speed_kmh * 1.6) or 0.0
        vfx.update_particle_emitter(dust_emitter, {
            anchor = { world = { x = st.pos.x + rear.x, y = st.pos.y + rear.y, z = st.pos.z + rear.z } },
            rate = dust_rate,
            lifetime = 0.9,
            size_start = 10.0,
            size_end = 36.0,
            velocity = { x = 0.0, y = 0.0, z = 26.0 },
            gravity = -12.0,
            color_start = { r = 0.82, g = 0.68, b = 0.48 },
            color_end = { r = 0.62, g = 0.50, b = 0.36 },
            alpha = 0.45,
            additive = true,
            emit_radius = 24.0,
        })
    end
    if engine_sound ~= nil then
        local pitch = math.max(0.7, math.min(2.2, 0.75 + (st.rpm - 800.0) / 3600.0))
        local vol = mounted and 0.65 or 0.25
        audio.update_sound(engine_sound, vol, pitch, st.pos)
    end

    update_hud(st.speed_kmh, st.rpm)
end

function on_event_v02(kind, data)
    if kind == "movement-tick" then
        if data.actor == PLAYER then
            tick_buggy()
        end
    elseif kind == "input-action" and data.pressed then
        if data.name == "buggy.spawn" then
            spawn_buggy_near_player()
        elseif data.name == "buggy.enter" then
            if buggy ~= nil then
                toggle_mount()
            end
        elseif data.name == "buggy.trunk" then
            if buggy ~= nil then
                vehicles.open_vehicle_trunk(buggy)
            end
        end
    elseif kind == "vehicle-impact" then
        vfx.burst_particles({
            anchor = { world = data.point },
            rate = 0.0,
            burst_count = 18,
            lifetime = 0.45,
            size_start = 5.0,
            size_end = 1.5,
            velocity = { x = data.normal.x * 120.0, y = data.normal.y * 120.0, z = 90.0 },
            gravity = -360.0,
            color_start = { r = 1.0, g = 0.85, b = 0.35 },
            color_end = { r = 1.0, g = 0.25, b = 0.05 },
            alpha = 0.95,
            additive = true,
            emit_radius = 6.0,
        })
    end
end
