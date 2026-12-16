--!strict
-- Code Mods 0.3.1 Reference Showcase: Dynamic Raycast Acoustics & Helmet Muffling
-- Demonstrates:
--   1. Declarative native Rust category rule (0 Wasm calls per sound)
--   2. Batched on_sounds_start hook registered at init
--   3. 16-ray acoustic room probing with spatial.raycast_batch(rays, "sound")
--   4. Custom 12-field I3DL2 listener reverb override (world_sim.set_listener_override)
--   5. Live lock-free per-sound modulation in on_audio_tick + cleanup in on_sounds_stop

local PROBE_DIRS = {
    { x = 1.0, y = 0.0, z = 0.0 },
    { x = -1.0, y = 0.0, z = 0.0 },
    { x = 0.0, y = 1.0, z = 0.0 },
    { x = 0.0, y = -1.0, z = 0.0 },
    { x = 0.707, y = 0.707, z = 0.0 },
    { x = -0.707, y = 0.707, z = 0.0 },
    { x = 0.707, y = -0.707, z = 0.0 },
    { x = -0.707, y = -0.707, z = 0.0 },
    { x = 0.0, y = 0.0, z = 1.0 },
    { x = 0.5, y = 0.5, z = 0.707 },
    { x = -0.5, y = 0.5, z = 0.707 },
    { x = 0.5, y = -0.5, z = 0.707 },
    { x = -0.5, y = -0.5, z = 0.707 },
    { x = 0.707, y = 0.0, z = 0.707 },
    { x = -0.707, y = 0.0, z = 0.707 },
    { x = 0.0, y = 0.707, z = 0.707 },
}

local PROBE_RANGE = 1600.0
local probe_accum = 0.0
local enclosure_ratio = 0.0
local tracked_shots: { [number]: boolean } = {}

function on_init()
    -- 1. Native host-side rule: controlled footstep send/gain with zero Wasm calls per sound.
    audio_live.set_category_rule("footstep", {
        send_scale = 0.85,
        level_db = -1.0,
    })

    -- 2. Opt-in once-per-frame batched start hook for high-impact combat & voice sounds.
    audio_live.register_sound_hook({ "shot", "explosion", "voice" })

    log.info("dynamic-acoustics-helmet: initialized (16-ray sound probes + batched audio hooks)")
end

local function clamp(x: number, lo: number, hi: number): number
    if x < lo then
        return lo
    elseif x > hi then
        return hi
    end
    return x
end

local function update_room_acoustics()
    local lis = audio_live.listener()
    local rays = {}
    for i = 1, #PROBE_DIRS do
        local d = PROBE_DIRS[i]
        rays[i] = {
            from = lis.position,
            to = {
                x = lis.position.x + d.x * PROBE_RANGE,
                y = lis.position.y + d.y * PROBE_RANGE,
                z = lis.position.z + d.z * PROBE_RANGE,
            },
        }
    end

    local hits = spatial.raycast_batch(rays, "sound")
    if not hits then
        return
    end

    local hit_count = 0
    local sum_dist = 0.0
    for i = 1, #PROBE_DIRS do
        local h = hits[i]
        if h then
            hit_count += 1
            sum_dist += h.distance
        end
    end

    enclosure_ratio = hit_count / #PROBE_DIRS
    if enclosure_ratio < 0.25 and not lis.interior then
        -- Open exterior sky: clear listener override so vanilla / zone reverb plays naturally.
        world_sim.set_listener_override(nil, 200)
        return
    end

    local mean_dist = if hit_count > 0 then sum_dist / hit_count else PROBE_RANGE
    -- Map room size (mean wall distance) & enclosure to a valid 12-field I3DL2 preset.
    local decay_time = clamp(0.35 + (mean_dist / 500.0) * 1.4, 0.25, 4.5)
    local room_mb = math.floor(clamp(-2600.0 + enclosure_ratio * 1800.0, -3500.0, -400.0))
    local refl_delay = clamp((mean_dist / 1000.0) * 0.04, 0.002, 0.12)
    local rev_delay = clamp(refl_delay * 1.5, 0.005, 0.08)

    world_sim.set_listener_override({
        room = room_mb,
        room_hf = -450,
        room_rolloff = 0.0,
        decay_time = decay_time,
        decay_hf_ratio = 0.65,
        reflections = -1200,
        reflections_delay = refl_delay,
        reverb = -400,
        reverb_delay = rev_delay,
        diffusion = 85.0,
        density = 90.0,
        hf_reference = 5000.0,
    }, 150)
end

function on_sounds_start(items)
    local out = {}
    local lis = audio_live.listener()
    for i = 1, #items do
        local item = items[i]
        local dec = item.built_in
        if item.info.category == "shot" or item.info.category == "explosion" then
            tracked_shots[item.info.id] = true
            if lis.interior then
                dec.send = clamp((dec.send or 0.4) + enclosure_ratio * 0.3, 0.0, 1.0)
            else
                dec.send = clamp((dec.send or 0.3) + enclosure_ratio * 0.2, 0.0, 1.0)
            end
        elseif item.info.category == "voice" and lis.interior then
            dec.muffle = clamp(enclosure_ratio * 0.2, 0.0, 0.4)
        end
        out[i] = dec
    end
    return out
end

function on_audio_tick(dt: number)
    probe_accum += dt
    if probe_accum >= 0.2 then
        probe_accum = 0.0
        update_room_acoustics()
    end

    -- Smoothly modulate tracked active sounds when enclosure shifts.
    local active = audio_live.active_sounds()
    for i = 1, #active do
        local s = active[i]
        if tracked_shots[s.id] then
            audio_live.set_send(s.id, clamp(0.25 + enclosure_ratio * 0.5, 0.0, 1.0), 80)
        end
    end
end

function on_sounds_stop(ids)
    for i = 1, #ids do
        tracked_shots[ids[i]] = nil
    end
end

function on_shutdown()
    -- Listener reverb overrides and declarative category rules are automatically retired
    -- by the host when this mod unloads; shutdown callbacks must not perform world/audio mutations.
    tracked_shots = {}
end
