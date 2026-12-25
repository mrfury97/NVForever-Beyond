-- SPDX-License-Identifier: MIT OR Apache-2.0
-- [design] A fixed outdoor study area. Only the host moves the front.
local PLAYER = 0x14
local owned = {}
local enabled = false
local failed = false
local ticks = 0
local splashed = false
local anchor = nil
local mask = nil

local function stop()
    for i = #owned, 1, -1 do
        if surface_weather.clear_layer(owned[i]) then
            table.remove(owned, i)
        end
    end
    anchor = nil
    mask = nil
    splashed = false
    ticks = 0
end

local function add(name, patch)
    if surface_weather.set_layer(name, patch) then
        table.insert(owned, name)
        return true
    end
    failed = true
    log.warn("Surface trip could not install " .. name .. ". Toggle enabled to retry.")
    stop()
    return false
end

local function begin(pos)
    -- Snap to a cell center so the radial no-pool mask reaches full strength.
    local x = math.floor(pos.x / 96) * 96 + 48
    local y = math.floor(pos.y / 96) * 96 + 48
    anchor = {x = x, y = y}
    mask = {x = x + 288, y = y}

    -- The front crosses the origin at 12 seconds. Rewriting it every tick
    -- would reset its host-integrated center.
    if not add("01-front", {
        center = {x = x - 576, y = y}, radius = 480,
        velocity = {x = 48, y = 0}, wind = {x = 80, y = 12},
        rain = 1, wetness = 0.55, accumulation = 0.8,
        evaporation = 0.015, drainage = 0.18,
        height_influence = 0.8, diffuse_influence = 0.12,
    }) then return end
    if not add("02-dirt", {
        center = anchor, radius = 640, material = "dirt",
        absorption = 0.9, pooling = 0.14,
    }) then return end
    if not add("03-metal", {
        center = anchor, radius = 640, material = "metal",
        absorption = 0.01, pooling = 1,
    }) then return end
    if config.get_bool("flash_flood") and not add("04-basin", {
        center = anchor, radius = 192, flood = true,
        absorption = 0, pooling = 1, drainage = 0.01,
    }) then return end
    if not add("05-snow", {
        center = {x = x, y = y + 480}, radius = 192,
        snow = 1, accumulation = 0.35,
    }) then return end
    if not add("06-dust", {
        center = {x = x, y = y - 480}, radius = 192,
        dust = 1, accumulation = 0.35,
    }) then return end
    -- Sorted last so this takes precedence over the material profiles.
    if not add("07-no-pool", {
        center = mask, radius = 224, pooling = 0,
        -- Eight south-to-north rows, 0 drains fully and f admits rain.
        mask = "ffffffff" .. "ff8448ff" .. "f400004f" .. "f400004f"
            .. "f400004f" .. "f400004f" .. "ff8448ff" .. "ffffffff",
        evaporation = 0.6, drainage = 1, flood = false,
    }) then return end
    log.info(string.format("Surface trip started at XY (%.0f, %.0f). Mask at (%.0f, %.0f).",
        x, y, mask.x, mask.y))
end

local function report(label, pos)
    local s = surface_weather.sample(pos)
    if not s then
        log.info("Surface trip " .. label .. " has no active sample")
        return
    end
    log.info(string.format(
        "Surface trip %s XY(%.0f,%.0f) rain=%.2f exposure=%.2f wet=%.2f pool=%.2f runoff=%.3f flood=%.2f mud=%.2f snow=%.2f dust=%.2f track=%.2f wind=(%.1f,%.1f)",
        label, pos.x, pos.y, s.rain, s.exposure, s.wetness, s.pool, s.runoff,
        s.flood, s.mud, s.snow, s.dust, s.track, s.wind.x, s.wind.y))
end

local function configure()
    stop()
    enabled = config.get_bool("enabled") == true
    failed = false
end

function on_init()
    events.subscribe("tick")
    events.subscribe("game-loaded")
    configure()
end

function on_config_changed(key)
    if key ~= "debug_samples" then configure() end
end

function on_event(kind, _data)
    if kind == "game-loaded" then
        configure()
        return
    end
    if kind ~= "tick" then return end
    if not anchor and #owned > 0 then
        stop() -- retry any rejected clears before starting another run
        return
    end
    if not enabled or failed then return end
    local state = weather.get_state()
    if not state or state.is_interior then
        if anchor then stop() end
        return
    end
    if not anchor then
        local pos = actors.get_position(PLAYER)
        if not pos then return end
        if not surface_weather or not surface_weather.available() then
            failed = true
            log.warn("Surface weather unavailable. Use a build with the surface weather extension.")
            return
        end
        begin(pos)
        return
    end
    ticks += 1
    if ticks % 30 ~= 0 then return end
    local pos = actors.get_position(PLAYER)
    if not pos then return end
    if not splashed then
        local sample = surface_weather.sample(pos)
        if sample and sample.pool >= 0.15 then
            splashed = surface_weather.impulse(pos, 72, 0.8) == true
        end
    end
    if ticks % 120 == 0 and config.get_bool("debug_samples") then
        report("player", pos)
        report("basin", anchor)
        report("mask", mask)
    end
end

-- No shutdown mutation. The host retires owned layers on unload.
