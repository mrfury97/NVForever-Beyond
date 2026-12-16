--!strict
-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Zero-ESP Mechanical Grapple-Swinging, Ledge-Mantle Parkour & Time-Dilation Demo
-- (Code Mods 0.2 / Luau)
--
-- This example demonstrates how a Zero-ESP Code Mod composes five API 0.2 interfaces:
--   1. `spatial.raycast`          — find a high grapple anchor point in the live physics world.
--   2. `physics.attach_tether`    — solve a pendulum constraint inside the character fixed substep,
--      plus `physics.set_air_control`, `physics.add_impulse`, `physics.find_ledge`, and
--      `physics.set_time_scale`.
--   3. `input.register_action` + `events_v02.subscribe("input-action")` — bind mod-scoped keys
--      without clobbering vanilla controls.
--   4. `camera.set_layer` + `vfx.set_rope` + `vfx.set_post_process_layer` — layered visual
--      feedback that composes deterministically with other mods and reverts on release.
--   5. `audio.play_sound_3d`      — spatialized WAV playback confined to this package's `assets/`.

local PLAYER_REF = 0x14
local GRAPPLE_FIRE_WAV = "assets/audio/grapple_fire.wav"

-- Every layered modifier (camera, air-control, time-scale, post-process) is keyed by a
-- mod-local layer name so clearing or unloading this mod leaves vanilla and other mods intact.
local LAYER_CAMERA = "grapple-swing-cam"
local LAYER_AIR = "grapple-swing-air"
local LAYER_SLOWMO_TIME = "grapple-swing-slowmo"
local LAYER_SLOWMO_POST = "grapple-swing-slowmo-post"

local swing_stiffness = 55.0
local swing_fov_boost = 14.0
local swing_bank_deg = 11.0
local slowmo_scale = 0.25
local auto_demo_swing = false

local fn_demo_swing = 0
local tick_count = 0
local swing_active = false
local swing_anchor: { x: number, y: number, z: number }? = nil
local tether_handle: OwnedHandle? = nil
local grapple_core_handle: OwnedHandle? = nil
local grapple_sheath_handle: OwnedHandle? = nil
local slowmo_active = false
local demo_triggered = false
local swing_bank_sign = 1.0

-- Read typed settings from `config.toml` (and live overrides on `on_config_changed`).
local function read_config()
    local st = config.get_float("swing_stiffness")
    if st ~= nil then
        swing_stiffness = math.clamp(st, 10.0, 150.0)
    end
    local fov = config.get_float("swing_fov_boost")
    if fov ~= nil then
        swing_fov_boost = math.clamp(fov, 0.0, 30.0)
    end
    local bank = config.get_float("swing_bank_deg")
    if bank ~= nil then
        swing_bank_deg = math.clamp(bank, 0.0, 25.0)
    end
    local ts = config.get_float("slowmo_scale")
    if ts ~= nil then
        slowmo_scale = math.clamp(ts, 0.1, 1.0)
    end
    local ad = config.get_bool("auto_demo_swing")
    if ad ~= nil then
        auto_demo_swing = ad
    end
end

-- Query the player's current world position (X/Y/Z in game units) and Z heading (degrees).
local function player_pose(): (number, number, number, number)
    local ok_x, px = pcall(script.call, "GetPos", PLAYER_REF, { "X" })
    local ok_y, py = pcall(script.call, "GetPos", PLAYER_REF, { "Y" })
    local ok_z, pz = pcall(script.call, "GetPos", PLAYER_REF, { "Z" })
    local ok_a, heading = pcall(script.call, "GetAngle", PLAYER_REF, { "Z" })
    local x = if ok_x and type(px) == "number" then px else 0.0
    local y = if ok_y and type(py) == "number" then py else 0.0
    local z = if ok_z and type(pz) == "number" then pz else 0.0
    local deg = if ok_a and type(heading) == "number" then heading else 0.0
    return x, y, z, deg
end

-- Convert Fallout Z heading (0 deg = North/+Y, 90 deg = East/+X) into forward and right unit vectors.
local function heading_vectors(deg: number): (number, number, number, number)
    local rad = math.rad(deg)
    local fwd_x = math.sin(rad)
    local fwd_y = math.cos(rad)
    local right_x = math.cos(rad)
    local right_y = -math.sin(rad)
    return fwd_x, fwd_y, right_x, right_y
end

-- Update the retained 3D grapple cable (`vfx.set_rope`) every tick so it tracks the player's launcher.
local function update_grapple_line(px: number, py: number, pz: number, deg: number)
    local anchor = swing_anchor
    if anchor == nil then
        return
    end
    local fwd_x, fwd_y, right_x, right_y = heading_vectors(deg)
    -- Offset the line origin slightly forward and right of the upper torso so the cable
    -- reads cleanly in both first-person and third-person cameras.
    local launcher_pos = {
        x = px + fwd_x * 38.0 + right_x * 16.0,
        y = py + fwd_y * 38.0 + right_y * 16.0,
        z = pz + 96.0,
    }
    -- Outer translucent sheath + bright braided steel core, passing the previous OwnedHandle
    -- back to `vfx.set_rope` to update in place without churning handles.
    local sheath_h, _ = vfx.set_rope(grapple_sheath_handle, {
        start = launcher_pos,
        ["end"] = anchor,
        width = 7.5,
        color = { r = 0.85, g = 0.92, b = 1.0 },
        alpha = 0.42,
        sag = 6.0,
        segments = 10,
        emissive = true,
    })
    if sheath_h ~= nil then
        grapple_sheath_handle = sheath_h
    end

    local core_h, _ = vfx.set_rope(grapple_core_handle, {
        start = launcher_pos,
        ["end"] = anchor,
        width = 3.2,
        color = { r = 2.4, g = 2.4, b = 2.6 },
        alpha = 1.0,
        sag = 6.0,
        segments = 10,
        emissive = true,
    })
    if core_h ~= nil then
        grapple_core_handle = core_h
    end
end

-- Detach the active pendulum tether and release all swing-scoped VFX, camera, and air-control layers.
local function stop_swing()
    if tether_handle ~= nil then
        physics.detach_tether(tether_handle)
        tether_handle = nil
    end
    if grapple_core_handle ~= nil then
        mod_scope.release_handle(grapple_core_handle)
        grapple_core_handle = nil
    end
    if grapple_sheath_handle ~= nil then
        mod_scope.release_handle(grapple_sheath_handle)
        grapple_sheath_handle = nil
    end
    if swing_active then
        camera.clear_layer(LAYER_CAMERA)
        mod_scope.clear_layer(LAYER_AIR)
        swing_active = false
        swing_anchor = nil
        log.info("grapple-swing: grapple line released")
    end
end

-- Fire the mechanical grapple launcher: raycast for a high anchor, attach a pendulum tether,
-- apply an initial launch impulse, and layer camera + 3D audio feedback.
local function start_swing()
    stop_swing()
    local px, py, pz, deg = player_pose()
    local fwd_x, fwd_y, right_x, right_y = heading_vectors(deg)

    -- 1. Spatial query: raycast forward and upward to latch onto rooftops, towers, or cliffs.
    local eye = { x = px, y = py, z = pz + 110.0 }
    local probe_end = {
        x = px + fwd_x * 1600.0 + right_x * 120.0,
        y = py + fwd_y * 1600.0 + right_y * 120.0,
        z = pz + 850.0,
    }
    local hit, _ = spatial.raycast(eye, probe_end)
    local anchor: { x: number, y: number, z: number }
    if hit ~= nil and hit.distance > 180.0 then
        anchor = {
            x = hit.point.x,
            y = hit.point.y,
            z = math.max(hit.point.z, pz + 260.0),
        }
    else
        -- Open-sky fallback: anchor high above the forward skyline so testing in flat areas works.
        anchor = {
            x = px + fwd_x * 520.0 + right_x * 90.0,
            y = py + fwd_y * 520.0 + right_y * 90.0,
            z = pz + 560.0,
        }
    end

    -- 2. Physics tether: attach a pendulum constraint solved inside the character fixed substep.
    local dx = anchor.x - px
    local dy = anchor.y - py
    local dz = anchor.z - (pz + 96.0)
    local dist = math.sqrt(dx * dx + dy * dy + dz * dz)
    local rest_length = math.clamp(dist * 0.92, 160.0, 1400.0)

    local h, err = physics.attach_tether(
        PLAYER_REF,
        anchor,
        rest_length,
        swing_stiffness,
        3.5,
        "pendulum"
    )
    if h == nil then
        if err ~= nil then
            log.warn("grapple-swing: attach_tether failed (" .. err.code .. "): " .. err.message)
        end
        return
    end

    tether_handle = h
    swing_anchor = anchor
    swing_active = true
    swing_bank_sign = -swing_bank_sign

    -- Boost air steering while tethered and give an initial forward-upward launch impulse.
    physics.set_air_control(
        { name = LAYER_AIR, priority = 10, weight = 1.0, mode = "override" },
        2.5
    )
    physics.add_impulse(PLAYER_REF, {
        x = fwd_x * 260.0,
        y = fwd_y * 260.0,
        z = 340.0,
    })

    -- 3. Camera layer: add subtle FOV boost, directional bank roll, and launch trauma shake.
    camera.set_layer(
        { name = LAYER_CAMERA, priority = 15, weight = 1.0, mode = "override" },
        {
            fov_offset = swing_fov_boost,
            roll_deg = swing_bank_deg * swing_bank_sign,
            trauma_shake = 0.20,
        }
    )

    update_grapple_line(px, py, pz, deg)

    -- 4. Spatial 3D audio: play package-confined grapple launch WAV at the player's launcher.
    audio.play_sound_3d(
        GRAPPLE_FIRE_WAV,
        { x = px, y = py, z = pz + 100.0 },
        0.9,
        0.96 + random.next_f32() * 0.12,
        150.0,
        2400.0
    )

    log.info(string.format(
        "grapple-swing: latched pendulum tether to (%.1f, %.1f, %.1f) len=%.1f",
        anchor.x,
        anchor.y,
        anchor.z,
        rest_length
    ))
end

-- Probe ahead with 4-stage `physics.find_ledge` and vault over climbable ledges.
local function try_ledge_mantle()
    local px, py, pz, deg = player_pose()
    local fwd_x, fwd_y = heading_vectors(deg)
    local ledge, _ = physics.find_ledge(
        { x = px, y = py, z = pz },
        { x = fwd_x, y = fwd_y, z = 0.0 },
        160.0,
        120.0
    )
    if ledge ~= nil then
        physics.set_velocity(PLAYER_REF, {
            x = fwd_x * 240.0,
            y = fwd_y * 240.0,
            z = math.clamp(ledge.ledge_height * 4.0 + 180.0, 260.0, 620.0),
        })
        log.info(string.format("grapple-swing: ledge mantle vault (height=%.1f)", ledge.ledge_height))
    end
end

-- Toggle layered world/player time dilation (`physics.set_time_scale`) + post-process tint.
local function toggle_slowmo()
    slowmo_active = not slowmo_active
    if slowmo_active then
        physics.set_time_scale(
            { name = LAYER_SLOWMO_TIME, priority = 20, weight = 1.0, mode = "override" },
            slowmo_scale,
            0.90
        )
        vfx.set_post_process_layer(
            { name = LAYER_SLOWMO_POST, priority = 20, weight = 0.65, mode = "override" },
            {
                chromatic_aberration = 0.12,
                vignette_intensity = 0.22,
                grade_tint = { r = 0.78, g = 0.96, b = 1.15 },
                saturation = 1.12,
            }
        )
        log.info("grapple-swing: layered slow-motion engaged")
    else
        mod_scope.clear_layer(LAYER_SLOWMO_TIME)
        vfx.clear_post_process_layer(LAYER_SLOWMO_POST)
        log.info("grapple-swing: layered slow-motion disengaged")
    end
end

function on_init()
    read_config()
    -- Register mod-scoped actions; the engine dispatches press/release via `on_event_v02`.
    input.register_action("grapple_swing", "KeyE")
    input.register_action("mantle", "KeyF")
    input.register_action("time_dilation", "KeyG")
    hooks.register("fall-damage")
    events.subscribe("tick")
    events_v02.subscribe("input-action")
    fn_demo_swing = script.register_function("GrappleSwing_DemoSwing", {}, "text")
    log.info("Grapple Swing & Parkour 0.2 initialized (E=swing, F=mantle, G=slow-motion, console GrappleSwing_DemoSwing)")
end

function on_call(id: number, _args: { any }, _ctx: any)
    if id == fn_demo_swing then
        start_swing()
        return "swinging"
    end
    return nil
end

function on_hook(kind: HookKind, _data: any): number?
    if kind == "fall-damage" and swing_active then
        return 0.0
    end
    return nil
end

function on_event_v02(kind: EventKindV02, data: any)
    if kind == "input-action" then
        if data.name == "grapple_swing" then
            if data.pressed then
                start_swing()
            else
                stop_swing()
            end
        elseif data.name == "mantle" and data.pressed then
            try_ledge_mantle()
        elseif data.name == "time_dilation" and data.pressed then
            toggle_slowmo()
        end
    end
end

function on_event(kind: EventKind, _data: any)
    if kind == "tick" then
        tick_count += 1
        if auto_demo_swing and not demo_triggered and tick_count >= 12 then
            demo_triggered = true
            start_swing()
        end
        if swing_active then
            local px, py, pz, deg = player_pose()
            update_grapple_line(px, py, pz, deg)
        end
    end
end

function on_config_changed(_key: string)
    read_config()
    log.info("Grapple Swing & Parkour configuration updated")
end

function on_shutdown()
    -- The host automatically retires every owned tether, rope, camera/time layer, and keybind.
    log.info("Grapple Swing & Parkour shutting down; host will retire all tethers, beams, camera layers, and binds")
end
