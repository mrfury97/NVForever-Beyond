-- A-Life & Spatial Acoustics Showcase (Code Mods 0.3 Pillar 8: world-sim)
-- Registers 3 live A-Life simulation agents:
--   1) "outpost-merchant-convoy" (caravan): enters stream-in radius ahead of
--      the starting road and auto-materializes visibly in-world.
--   2) "ridge-scout-patrol" (squad): patrols off-screen near Canyon Ridge (virtual-offscreen).
--   3) "canyon-supply-runner" (vehicle): patrols off-screen near Trading Post Beta (virtual-offscreen).
-- Registers a spatial I3DL2 Canyon reverb/occlusion zone over the starting road and
-- renders a crisp 2D HUD monitor showing live coordinates, streaming states,
-- distances, off-screen tick counts, and active reverb telemetry.

local player_anchor = { x = -71680.0, y = 2048.0, z = 8370.0 }
local y_positions = { 0.082, 0.114, 0.146, 0.186 }

local agents = {}
local tick_counts = {
    ["outpost-merchant-convoy"] = 0,
    ["ridge-scout-patrol"] = 0,
    ["canyon-supply-runner"] = 0,
}
local hud_lines = {}
local hud_frame = 0

local function dist3(a, b)
    local dx = a.x - b.x
    local dy = a.y - b.y
    local dz = a.z - b.z
    return math.sqrt(dx * dx + dy * dy + dz * dz)
end

local function set_hud_line(idx, text, color)
    local h = hud_lines[idx]
    if not h then
        return
    end
    hud_overlay.update_text(h, {
        x = 0.032,
        y = y_positions[idx],
        text = text,
        font_size = 13.0,
        color = color,
        shadow = true,
        z_order = 11,
    })
end

local function update_hud()
    local list = world_sim.list_sim_agents()
    local by_key = {}
    for _, snap in ipairs(list) do
        by_key[snap.agent_key] = snap
    end

    local order = {
        { key = "outpost-merchant-convoy", label = "MERCHANT CONVOY" },
        { key = "ridge-scout-patrol", label = "RIDGE SCOUT PATROL" },
        { key = "canyon-supply-runner", label = "SUPPLY RUNNER CONVOY" },
    }

    for idx, entry in ipairs(order) do
        local snap = by_key[entry.key]
        if snap then
            local d = dist3(player_anchor, snap.pos)
            local tag = (snap.state == "materialized-online")
                and "ONLINE [MATERIALIZED]"
                or "OFF-SCREEN [VIRTUAL]"
            local ticks = tick_counts[entry.key] or 0
            local txt = string.format(
                "%s | %s | (%.0f, %.0f) | d=%.0f | ticks=%d",
                entry.label, tag, snap.pos.x, snap.pos.y, d, ticks
            )
            local col = (snap.state == "materialized-online")
                and { r = 0.42, g = 1.0, b = 0.56, a = 1.0 }
                or { r = 1.0, g = 0.80, b = 0.36, a = 1.0 }
            set_hud_line(idx, txt, col)
        end
    end

    local rev = world_sim.get_active_reverb_zone()
    if rev then
        set_hud_line(
            4,
            string.format(
                "REVERB ZONE: %s [%s] | wet=%.2f | occl=+%.2f | blend=%.0f%%",
                rev.layer, string.upper(rev.preset), rev.wet_scale, rev.occlusion_boost, rev.blend_factor * 100.0
            ),
            { r = 0.48, g = 0.92, b = 1.0, a = 1.0 }
        )
    else
        set_hud_line(
            4,
            "REVERB ZONE: NONE (vanilla XCAS)",
            { r = 0.72, g = 0.76, b = 0.80, a = 1.0 }
        )
    end
end

function on_init()
    events.subscribe("tick")
    events_v03.subscribe("sim-agent-tick")
    events_v03.subscribe("sim-agent-materialized")
    events_v03.subscribe("sim-agent-dematerialized")

    -- Starting road directly ahead of player spawn (-71680, 2048 facing +Y North).
    local cx, cy = -71670.0, 2360.0
    local cz = spatial.sample_terrain_height(cx, cy) or 8370.0
    player_anchor.z = cz

    local h1, err1 = world_sim.register_sim_agent({
        agent_key = "outpost-merchant-convoy",
        kind = "caravan",
        world_id = 0,
        pos = { x = cx, y = cy, z = cz },
        route = {
            { x = cx + 160.0, y = cy + 15.0, z = cz },
            { x = cx - 160.0, y = cy - 15.0, z = cz },
        },
        speed = 26.0,
        stream_in_radius = 1400.0,
        stream_out_radius = 1800.0,
        tick_interval_secs = 0.5,
        payload = "route=outpost-alpha-beta;credits=850",
    })
    if not h1 then
        log.warn("alife-caravan: register caravan failed: " .. tostring(err1 and err1.message))
    else
        agents["outpost-merchant-convoy"] = h1
    end

    local h2, err2 = world_sim.register_sim_agent({
        agent_key = "ridge-scout-patrol",
        kind = "squad",
        world_id = 0,
        pos = { x = -64200.0, y = -41200.0, z = 8400.0 },
        route = {
            { x = -62800.0, y = -40400.0, z = 8400.0 },
            { x = -64600.0, y = -41800.0, z = 8400.0 },
        },
        speed = 115.0,
        stream_in_radius = 1024.0,
        stream_out_radius = 1536.0,
        tick_interval_secs = 0.5,
        payload = "sector=canyon-ridge",
    })
    if not h2 then
        log.warn("alife-caravan: register squad failed: " .. tostring(err2 and err2.message))
    else
        agents["ridge-scout-patrol"] = h2
    end

    local h3, err3 = world_sim.register_sim_agent({
        agent_key = "canyon-supply-runner",
        kind = "vehicle",
        world_id = 0,
        pos = { x = 24500.0, y = -36800.0, z = 8500.0 },
        route = {
            { x = 26400.0, y = -34200.0, z = 8500.0 },
            { x = 23900.0, y = -37500.0, z = 8500.0 },
        },
        speed = 185.0,
        stream_in_radius = 1024.0,
        stream_out_radius = 1536.0,
        tick_interval_secs = 0.5,
        payload = "sector=mesa-highway",
    })
    if not h3 then
        log.warn("alife-caravan: register convoy failed: " .. tostring(err3 and err3.message))
    else
        agents["canyon-supply-runner"] = h3
    end

    -- Spatial I3DL2 Canyon reverb & acoustic occlusion zone covering Outpost Alpha.
    local ok_rev, err_rev = world_sim.set_reverb_zone("canyon_basin", {
        world_id = 0,
        center = { x = -71680.0, y = 2048.0, z = cz },
        half_extents = { x = 1800.0, y = 1800.0, z = 640.0 },
        shape = "box",
        preset = "canyon",
        wet_scale = 1.25,
        occlusion_boost = 0.25,
        priority = 10,
        fade_distance = 256.0,
    })
    if not ok_rev then
        log.warn("alife-caravan: set_reverb_zone failed: " .. tostring(err_rev and err_rev.message))
    end

    -- Sleek 2D HUD monitor card (top-left).
    hud_overlay.draw_rect({
        x = 0.02,
        y = 0.03,
        w = 0.58,
        h = 0.21,
        fill = { r = 0.05, g = 0.07, b = 0.09, a = 0.86 },
        border_color = { r = 0.96, g = 0.68, b = 0.22, a = 0.95 },
        border_width = 2.0,
        z_order = 10,
    })

    hud_overlay.draw_text({
        x = 0.032,
        y = 0.044,
        text = "A-LIFE & ACOUSTICS // CODE MODS 0.3 PILLAR 8 (WORLD-SIM)",
        font_size = 15.0,
        color = { r = 1.0, g = 0.78, b = 0.26, a = 1.0 },
        shadow = true,
        z_order = 11,
    })

    for i, yp in ipairs(y_positions) do
        hud_lines[i] = hud_overlay.draw_text({
            x = 0.032,
            y = yp,
            text = "Initializing A-Life telemetry...",
            font_size = 13.0,
            color = { r = 0.92, g = 0.95, b = 0.98, a = 1.0 },
            shadow = true,
            z_order = 11,
        })
    end

    update_hud()
    log.info("alife-caravan: initialized 3 A-Life agents + canyon_basin reverb zone")
end

function on_event(kind, _data)
    if kind == "tick" then
        hud_frame = hud_frame + 1
        if hud_frame % 4 == 0 then
            update_hud()
        end
    end
end

function on_event_v03(ev)
    if ev.kind == "sim-agent-tick" then
        tick_counts[ev.agent_key] = (tick_counts[ev.agent_key] or 0) + 1
    elseif ev.kind == "sim-agent-materialized" then
        log.info("alife-caravan: materialized " .. tostring(ev.agent_key) .. " at Outpost Alpha")
        update_hud()
    elseif ev.kind == "sim-agent-dematerialized" then
        log.info("alife-caravan: dematerialized " .. tostring(ev.agent_key))
        update_hud()
    end
end
