-- SPDX-License-Identifier: GPL-3.0-or-later
-- Automaton Rig & IK Showcase (Code Mods 0.3 Pillar 5: anim-ik)
-- Spawns a skinned & animated .glb automaton upright in Goodsprings right in
-- front of the player, blends "idle_sway" + "arm_wave" clips, drives its amber
-- right arm with a live 2-bone IK target reaching toward a glowing cyan beacon,
-- arms an active physics-blended ragdoll on the player, and renders a HUD card.

local PLAYER = 0x00000014

local rig = nil
local beacon_mesh = nil
local beacon_light = nil
local rig_pos = nil
local sim_time = 0.0
local impulse_timer = 0.0

local function quat_z(rad)
    local h = rad * 0.5
    return { x = 0.0, y = 0.0, z = math.sin(h), w = math.cos(h) }
end

function on_init()
    events.subscribe("tick")

    -- Goodsprings showcase spot directly in front of the player camera on boot
    -- (player starts at (-71680, 2048) facing +Y North on the Goodsprings road).
    local ax, ay = -71675.0, 2310.0
    local az = spatial.sample_terrain_height(ax, ay) or 8370.0
    rig_pos = { x = ax, y = ay, z = az }

    local r, err = anim_ik.spawn_skinned_rig({
        asset_path = "assets/automaton.glb",
        pos = rig_pos,
        rot = quat_z(math.pi),
        scale = 58.0,
        initial_clip = "idle_sway",
        looping = true,
        speed = 1.0,
    })
    if not r then
        log.warn("automaton-rig-showcase: spawn_skinned_rig failed: " .. tostring(err and err.message))
        return
    end
    rig = r

    -- Blend second clip ("arm_wave") smoothly alongside "idle_sway".
    anim_ik.play_rig_clip(rig, "arm_wave", 0.65, 1.15, true, 0.2)

    -- Place a bright glowing cyan beacon orb within reach of the Automaton's amber right arm.
    -- Facing South (yaw = pi), local +X points toward world -X (left in player camera view).
    local bx, by, bz = ax - 66.0, ay - 28.0, az + 102.0
    beacon_mesh = vfx.spawn_mesh_instance({
        asset = "procedural:sphere",
        transform = {
            translation = { x = bx, y = by, z = bz },
            rotation = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
            scale = 0.7,
        },
        tint = { r = 0.2, g = 0.95, b = 1.0 },
        visible = true,
    })
    beacon_light = vfx.spawn_dynamic_light({
        kind = "point",
        position = { x = bx, y = by, z = bz },
        color = { r = 0.25, g = 0.95, b = 1.0 },
        intensity = 450.0,
        radius = 280.0,
        casts_shadows = false,
    })

    -- Drive Automaton right arm with live 2-bone IK toward the glowing beacon.
    anim_ik.set_ik_target("automaton_reach", {
        subject = { kind = "rig", handle = rig },
        solver = "two-bone",
        limb = "custom-chain",
        chain_bones = { "ShoulderR", "ElbowR", "HandR" },
        target_pos = { x = bx, y = by, z = bz },
        pole_vec = { x = ax - 20.0, y = ay + 40.0, z = az + 72.0 },
        weight = 1.0,
        iterations = 6,
    })

    -- Arm active physics-blended ragdoll on the player's upper body & fire an initial flinch impulse.
    anim_ik.set_active_ragdoll("goodsprings_flinch", {
        actor = PLAYER,
        bone_group = "upper-body",
        blend_weight = 0.65,
        stiffness = 50.0,
        damping = 6.5,
        max_angle_deg = 30.0,
    })
    anim_ik.impulse_active_ragdoll(PLAYER, "upper-body", { x = 180.0, y = -120.0, z = 30.0 }, 0.8)

    -- Crisp 2D HUD telemetry card (top-left).
    hud_overlay.draw_rect({
        x = 0.02,
        y = 0.03,
        w = 0.36,
        h = 0.20,
        fill = { r = 0.04, g = 0.08, b = 0.11, a = 0.84 },
        border_color = { r = 0.2, g = 0.92, b = 1.0, a = 0.95 },
        border_width = 2.0,
        z_order = 10,
    })

    local lines = {
        { y = 0.045, size = 16.0, color = { r = 0.25, g = 0.95, b = 1.0, a = 1.0 }, text = "CODE MODS 0.3 // PILLAR 5: ANIM-IK" },
        { y = 0.082, size = 13.0, color = { r = 0.94, g = 0.97, b = 1.0, a = 1.0 }, text = "RIG: automaton.glb (9 joints, skinned +Y->+Z)" },
        { y = 0.112, size = 13.0, color = { r = 0.72, g = 1.0, b = 0.78, a = 1.0 }, text = "BLEND: idle_sway (1.0) + arm_wave (0.65)" },
        { y = 0.142, size = 13.0, color = { r = 1.0, g = 0.78, b = 0.30, a = 1.0 }, text = "IK: TwoBone [ShoulderR->ElbowR->HandR] -> Beacon" },
        { y = 0.172, size = 13.0, color = { r = 0.95, g = 0.65, b = 0.95, a = 1.0 }, text = "RAGDOLL: upper-body spring-damper ARMED" },
    }
    for _, line in ipairs(lines) do
        hud_overlay.draw_text({
            x = 0.032,
            y = line.y,
            text = line.text,
            font_size = line.size,
            color = line.color,
            shadow = true,
            z_order = 11,
        })
    end

    log.info("automaton-rig-showcase: Pillar 5 anim-ik showcase initialized cleanly")
end

function on_event(kind, ev)
    if kind ~= "tick" or rig == nil or rig_pos == nil then
        return
    end
    local dt = (ev and ev.dt) or 0.016
    sim_time = sim_time + dt
    impulse_timer = impulse_timer + dt

    -- Gently orbit the glowing beacon within reach so IK tracks live every frame.
    local bx = rig_pos.x - 66.0 + math.cos(sim_time * 1.4) * 10.0
    local by = rig_pos.y - 28.0 + math.sin(sim_time * 1.4) * 8.0
    local bz = rig_pos.z + 102.0 + math.sin(sim_time * 2.2) * 12.0

    if beacon_mesh ~= nil then
        vfx.update_mesh_instance(
            beacon_mesh,
            {
                translation = { x = bx, y = by, z = bz },
                rotation = { x = 0.0, y = 0.0, z = 0.0, w = 1.0 },
                scale = 0.7,
            },
            true
        )
    end
    if beacon_light ~= nil then
        vfx.update_light(beacon_light, {
            kind = "point",
            position = { x = bx, y = by, z = bz },
            color = { r = 0.25, g = 0.95, b = 1.0 },
            intensity = 450.0,
            radius = 280.0,
            casts_shadows = false,
        })
    end
    anim_ik.set_ik_target("automaton_reach", {
        subject = { kind = "rig", handle = rig },
        solver = "two-bone",
        limb = "custom-chain",
        chain_bones = { "ShoulderR", "ElbowR", "HandR" },
        target_pos = { x = bx, y = by, z = bz },
        pole_vec = { x = rig_pos.x - 20.0, y = rig_pos.y + 40.0, z = rig_pos.z + 72.0 },
        weight = 1.0,
        iterations = 6,
    })

    if impulse_timer >= 3.0 then
        impulse_timer = 0.0
        anim_ik.impulse_active_ragdoll(PLAYER, "upper-body", { x = 140.0, y = -90.0, z = 20.0 }, 0.6)
    end
end
