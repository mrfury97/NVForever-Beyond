--!strict
-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Zero-ESP Dynamic Wasteland Dust Storm & Rad-Lightning (Code Mods 0.2 / Luau)

local LAYER_WEATHER = "wasteland-dust"
local LAYER_POST = "wasteland-dust-post"
local LAYER_MUSIC = "wasteland-dust-music"
local THUNDER_WAV = "assets/audio/rad_thunder.wav"
local WIND_WAV = "assets/audio/dust_wind.wav"
local PLAYER_REF = 0x14

local storm_intensity = 0.75
local dust_density = 0.70
local lightning_frequency = 0.50
local storm_music = true

local tick_count = 0
local storm_applied = false
local music_applied = false
local lightning_cooldown = 18
local active_flash_light: OwnedHandle? = nil
local active_thunder_sound: OwnedHandle? = nil
local active_bolt_handles: { OwnedHandle } = {}
local flash_ticks_left = 0

type BoltSeg = {
    a: { x: number, y: number, z: number },
    b: { x: number, y: number, z: number },
    width: number,
}
local active_bolt: { BoltSeg } = {}

local function read_config()
    local si = config.get_float("storm_intensity")
    if si ~= nil then
        storm_intensity = math.clamp(si, 0.0, 1.0)
    end
    local dd = config.get_float("dust_density")
    if dd ~= nil then
        dust_density = math.clamp(dd, 0.0, 1.0)
    end
    local lf = config.get_float("lightning_frequency")
    if lf ~= nil then
        lightning_frequency = math.clamp(lf, 0.0, 1.0)
    end
    local sm = config.get_bool("storm_music")
    if sm ~= nil then
        storm_music = sm
    end
end

local function player_pose(): (number, number, number, number)
    local ok_x, px = pcall(script.call, "GetPos", PLAYER_REF, { "X" })
    local ok_y, py = pcall(script.call, "GetPos", PLAYER_REF, { "Y" })
    local ok_z, pz = pcall(script.call, "GetPos", PLAYER_REF, { "Z" })
    local ok_a, heading = pcall(script.call, "GetAngle", PLAYER_REF, { "Z" })
    local x = if ok_x and type(px) == "number" then px else 0.0
    local y = if ok_y and type(py) == "number" then py else 0.0
    local z = if ok_z and type(pz) == "number" then pz else 0.0
    local deg = if ok_a and type(heading) == "number" then heading else 35.0
    return x, y, z, deg
end

local function release_thunder_sound()
    if active_thunder_sound ~= nil then
        audio.stop_sound(active_thunder_sound)
        active_thunder_sound = nil
    end
end

local function release_flash_handles()
    if active_flash_light ~= nil then
        mod_scope.release_handle(active_flash_light)
        active_flash_light = nil
    end
    for _, h in ipairs(active_bolt_handles) do
        mod_scope.release_handle(h)
    end
    table.clear(active_bolt_handles)
    table.clear(active_bolt)
    flash_ticks_left = 0
end

local function clear_storm()
    if storm_applied then
        weather.clear_layer(LAYER_WEATHER)
        vfx.clear_post_process_layer(LAYER_POST)
        storm_applied = false
    end
    if music_applied then
        audio.clear_music_layer(LAYER_MUSIC)
        music_applied = false
    end
    release_flash_handles()
    release_thunder_sound()
end

local function apply_storm(phase: number)
    if storm_intensity <= 0.01 then
        clear_storm()
        return
    end

    local gust = 1.0 + 0.35 * math.sin(phase * 0.08)
    local wind_x = (130.0 * storm_intensity + 45.0 * dust_density) * gust
    local wind_y = -45.0 * storm_intensity * math.cos(phase * 0.05)

    local ok, err = weather.set_layer(
        { name = LAYER_WEATHER, priority = 10, weight = storm_intensity, mode = "override" },
        {
            sky_zenith = { r = 0.56, g = 0.36, b = 0.19 },
            sky_horizon = { r = 0.80, g = 0.52, b = 0.26 },
            sky_lower = { r = 0.66, g = 0.42, b = 0.21 },
            sun_color = { r = 1.00, g = 0.70, b = 0.38 },
            ambient_color = { r = 0.40, g = 0.28, b = 0.17 },
            ambient_intensity = 0.85,
            directional_color = { r = 0.94, g = 0.66, b = 0.36 },
            directional_intensity = 0.75,
            rtgi_tint = { r = 1.05, g = 0.82, b = 0.58 },
            rtgi_bounce_multiplier = 0.90,
            fog_start = 180.0 + (1.0 - dust_density) * 400.0,
            fog_end = 1800.0 + (1.0 - dust_density) * 3200.0,
            fog_density = math.clamp(0.45 + 0.50 * dust_density, 0.0, 1.0),
            fog_color = { r = 0.74, g = 0.48, b = 0.25 },
            cloud_speed = 1.8 + 1.4 * storm_intensity,
            cloud_coverage = math.clamp(0.55 + 0.40 * storm_intensity, 0.0, 1.0),
            cloud_opacity = math.clamp(0.65 + 0.30 * dust_density, 0.0, 1.0),
            cloud_tint = { r = 0.76, g = 0.50, b = 0.28 },
            wind_vector = { x = wind_x, y = wind_y, z = 0.0 },
            wind_turbulence = 0.35 + 0.45 * storm_intensity,
            precipitation = {
                kind = "sandstorm",
                density = dust_density,
                speed = 1.2 + 0.6 * storm_intensity,
                tint = { r = 0.84, g = 0.60, b = 0.34 },
            },
        }
    )
    if not ok and err ~= nil then
        log.warn("dynamic-weather: set_layer failed (" .. err.code .. "): " .. err.message)
        return
    end

    local post_ok, post_err = vfx.set_post_process_layer(
        { name = LAYER_POST, priority = 10, weight = storm_intensity, mode = "override" },
        {
            vignette_intensity = 0.30 * dust_density,
            chromatic_aberration = 0.05 * storm_intensity,
            saturation = 0.88,
            contrast = 1.06,
            grade_tint = { r = 0.96, g = 0.80, b = 0.58 },
        }
    )
    if not post_ok and post_err ~= nil then
        log.warn("dynamic-weather: post layer failed (" .. post_err.code .. "): " .. post_err.message)
    end

    if storm_music then
        if not music_applied then
            local m_ok, m_err = audio.set_music_layer({
                name = LAYER_MUSIC,
                source = WIND_WAV,
                priority = 5,
                fade_secs = 2.0,
                loop_audio = true,
                volume = 0.55 * storm_intensity,
            })
            if m_ok then
                music_applied = true
            elseif m_err ~= nil then
                log.warn("dynamic-weather: music layer failed (" .. m_err.code .. "): " .. m_err.message)
            end
        end
    elseif music_applied then
        audio.clear_music_layer(LAYER_MUSIC)
        music_applied = false
    end

    if not storm_applied then
        storm_applied = true
        log.info(string.format(
            "storm layer active (intensity=%.2f dust=%.2f wind=%.1f)",
            storm_intensity,
            dust_density,
            wind_x
        ))
    end
end

local function spawn_jagged_bolt(
    base_x: number,
    base_y: number,
    base_z: number,
    right_x: number,
    right_y: number,
    fwd_x: number,
    fwd_y: number
)
    table.clear(active_bolt)
    local segments = 6
    local top_z = base_z + 1120.0
    local bottom_z = base_z - 120.0
    local prev = {
        x = base_x + right_x * ((random.next_f32() - 0.5) * 180.0),
        y = base_y + right_y * ((random.next_f32() - 0.5) * 180.0),
        z = top_z,
    }
    local mid_nodes: { { x: number, y: number, z: number } } = {}
    for i = 1, segments do
        local t = i / segments
        local z = top_z + (bottom_z - top_z) * t
        local zigzag = if i % 2 == 0 then 1.0 else -1.0
        local jitter = if i == segments then 0.0 else zigzag * (85.0 + random.next_f32() * 95.0)
        local depth_j = if i == segments then 0.0 else (random.next_f32() - 0.5) * 90.0
        local next_pt = {
            x = base_x + right_x * jitter + fwd_x * depth_j,
            y = base_y + right_y * jitter + fwd_y * depth_j,
            z = z,
        }
        table.insert(active_bolt, {
            a = prev,
            b = next_pt,
            width = 24.0 - 8.0 * t,
        })
        if i == 2 or i == 4 then
            table.insert(mid_nodes, next_pt)
        end
        prev = next_pt
    end

    -- Add 2 dramatic jagged forks branching off the main lightning trunk.
    for idx, anchor in ipairs(mid_nodes) do
        local side_dir = if idx == 1 then 1.0 else -1.0
        local knee = {
            x = anchor.x + right_x * (side_dir * (145.0 + random.next_f32() * 75.0)),
            y = anchor.y + right_y * (side_dir * (145.0 + random.next_f32() * 75.0)),
            z = anchor.z - (155.0 + random.next_f32() * 65.0),
        }
        local tip = {
            x = knee.x + right_x * (side_dir * (125.0 + random.next_f32() * 90.0)),
            y = knee.y + right_y * (side_dir * (125.0 + random.next_f32() * 90.0)),
            z = knee.z - (170.0 + random.next_f32() * 75.0),
        }
        table.insert(active_bolt, { a = anchor, b = knee, width = 13.0 })
        table.insert(active_bolt, { a = knee, b = tip, width = 8.0 })
    end

    -- Spawn retained outer glow + bright electric rad-cyan-green core segments
    -- via vfx.set_rope so the bolt renders solidly across every render frame
    -- during the strike window without render-vs-tick flicker.
    for _, seg in ipairs(active_bolt) do
        local halo_h, halo_err = vfx.set_rope(nil, {
            start = seg.a,
            ["end"] = seg.b,
            width = seg.width * 2.5,
            color = { r = 0.12, g = 3.2, b = 0.42 },
            alpha = 0.42,
            sag = 0.0,
            segments = 2,
            emissive = true,
        })
        if halo_h ~= nil then
            table.insert(active_bolt_handles, halo_h)
        elseif halo_err ~= nil then
            log.warn("dynamic-weather: set_rope halo failed (" .. halo_err.code .. "): " .. halo_err.message)
        end

        local core_h, core_err = vfx.set_rope(nil, {
            start = seg.a,
            ["end"] = seg.b,
            width = seg.width,
            color = { r = 0.85, g = 6.5, b = 1.9 },
            alpha = 1.0,
            sag = 0.0,
            segments = 2,
            emissive = true,
        })
        if core_h ~= nil then
            table.insert(active_bolt_handles, core_h)
        elseif core_err ~= nil then
            log.warn("dynamic-weather: set_rope core failed (" .. core_err.code .. "): " .. core_err.message)
        end
    end
    log.info(string.format(
        "jagged bolt spawned: segs=%d handles=%d strike=(%.1f,%.1f,%.1f)",
        #active_bolt,
        #active_bolt_handles,
        base_x,
        base_y,
        base_z
    ))
end

local function pulse_active_bolt()
    if #active_bolt == 0 or flash_ticks_left <= 0 then
        return
    end
    local pulse = math.clamp(flash_ticks_left / 24.0, 0.35, 1.0)
    -- Also emit per-frame white-hot inner electric filament via vfx.draw_beam.
    for _, seg in ipairs(active_bolt) do
        vfx.draw_beam({
            start = seg.a,
            ["end"] = seg.b,
            width = seg.width * 0.48 * pulse,
            color = { r = 4.5 * pulse, g = 9.0 * pulse, b = 5.5 * pulse },
            alpha = 1.0,
            sag = 0.0,
            segments = 2,
            emissive = true,
        })
    end
end

local function trigger_rad_strike()
    local px, py, pz, heading_deg = player_pose()
    local rad = math.rad(heading_deg)
    local fwd_x = math.sin(rad)
    local fwd_y = math.cos(rad)
    local right_x = math.cos(rad)
    local right_y = -math.sin(rad)

    -- Aim strike across the visible skyline/hills in front of the player camera.
    local dist = 1280.0 + random.next_f32() * 380.0
    local lateral = (random.next_f32() - 0.5) * 320.0
    local strike_x = px + fwd_x * dist + right_x * lateral
    local strike_y = py + fwd_y * dist + right_y * lateral
    local strike_z = pz + 90.0
    local strike_pos = { x = strike_x, y = strike_y, z = strike_z }

    -- Moderate emerald-tinted sky flash so the electric bolt stands out crisply.
    local flash_color = { r = 0.30, g = 0.85, b = 0.40 }
    local ok, err = weather.trigger_lightning(strike_pos, 0.28 * storm_intensity, flash_color)
    if not ok and err ~= nil then
        log.warn("dynamic-weather: lightning failed: " .. err.message)
        return
    end

    release_flash_handles()
    spawn_jagged_bolt(strike_x, strike_y, strike_z, right_x, right_y, fwd_x, fwd_y)

    local light_h = vfx.spawn_dynamic_light({
        kind = "point",
        position = { x = strike_x, y = strike_y, z = strike_z + 240.0 },
        color = { r = 0.45, g = 1.0, b = 0.55 },
        intensity = 4200.0 * storm_intensity,
        radius = 2800.0,
        casts_shadows = false,
        flicker_amplitude = 0.30,
        flicker_hz = 22.0,
    })
    if light_h ~= nil then
        active_flash_light = light_h
    end
    flash_ticks_left = 26
    pulse_active_bolt()

    -- Soft dust burst kicked up near the lightning ground strike.
    vfx.burst_particles({
        position = { x = strike_x, y = strike_y, z = strike_z },
        velocity = { x = 35.0, y = -15.0, z = 45.0 },
        spread_angle = 1.1,
        rate = 0.0,
        lifetime = 1.6,
        size_start = 42.0,
        size_end = 110.0,
        color_start = { r = 0.72, g = 0.56, b = 0.36 },
        color_end = { r = 0.58, g = 0.44, b = 0.28 },
        alpha = 0.26,
        gravity = -8.0,
        burst_count = 14,
    })

    release_thunder_sound()
    local snd_h, snd_err = audio.play_sound_3d(
        THUNDER_WAV,
        strike_pos,
        0.95 * storm_intensity,
        0.92 + random.next_f32() * 0.16,
        400.0,
        4500.0
    )
    if snd_h ~= nil then
        active_thunder_sound = snd_h
    elseif snd_err ~= nil then
        log.warn("dynamic-weather: thunder failed: " .. snd_err.message)
    end

    log.info("rad-lightning strike triggered with jagged bolt, dynamic light, and 3D thunder SFX")
end

function on_init()
    read_config()
    events.subscribe("game-loaded")
    events.subscribe("tick")
    log.info(string.format(
        "Dynamic Wasteland Weather 0.2 initialized (intensity=%.2f, dust=%.2f, lightning=%.2f, music=%s)",
        storm_intensity,
        dust_density,
        lightning_frequency,
        tostring(storm_music)
    ))
end

function on_event(kind: EventKind, _data: any)
    if kind == "game-loaded" then
        local st = weather.get_state()
        if st ~= nil and not st.is_interior then
            apply_storm(0)
        end
    elseif kind == "tick" then
        tick_count += 1
        local st = weather.get_state()
        if st == nil or st.is_interior then
            clear_storm()
            return
        end

        if not storm_applied or (tick_count % 15 == 0) then
            apply_storm(tick_count)
        end

        if flash_ticks_left > 0 then
            pulse_active_bolt()
            flash_ticks_left -= 1
            if flash_ticks_left == 0 then
                release_flash_handles()
            end
        end

        if lightning_frequency > 0.01 and storm_intensity > 0.05 then
            lightning_cooldown -= 1
            if lightning_cooldown <= 0 then
                trigger_rad_strike()
                local base_wait = math.floor(140.0 * (1.15 - lightning_frequency))
                lightning_cooldown = math.max(30, base_wait + math.floor(random.next_f32() * 60.0))
            end
        end
    end
end

function on_config_changed(_key: string)
    read_config()
    local st = weather.get_state()
    if st ~= nil and not st.is_interior then
        apply_storm(tick_count)
    else
        clear_storm()
    end
    log.info("Dynamic Wasteland Weather configuration updated")
end

function on_shutdown()
    log.info("Dynamic Wasteland Weather shutting down; host will retire all layers and handles")
end
