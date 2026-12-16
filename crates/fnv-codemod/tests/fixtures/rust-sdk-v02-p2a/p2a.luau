-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Luau twin of rust-sdk-v02-p2a fixture.
local run_all_id, bad_id, clear_id, trap_id, perm_id
local light_h, sound_h

local function err_code(_val, err)
    if err ~= nil then
        return "err:" .. err.code
    end
    return "ok"
end

local function storm_spec(name)
    return { name = name, priority = 10, weight = 0.75, mode = "override" }
end

local function sample_light(intensity)
    return {
        kind = "point",
        position = { x = 10, y = 20, z = 30 },
        color = { r = 1.0, g = 0.8, b = 0.4 },
        intensity = intensity,
        radius = 512.0,
        inner_angle = 0.0,
        outer_angle = 0.6,
        casts_shadows = false,
        flicker_amplitude = 0.1,
        flicker_hz = 4.0,
    }
end

local function sample_bone_light(intensity)
    local l = sample_light(intensity)
    l.position = nil
    l.anchor = { actor = 0x14, bone = "Weapon", local_offset = { x = 0, y = 0, z = 8 } }
    return l
end

local function sample_beam(segments)
    return {
        start = { x = 0, y = 0, z = 10 },
        ["end"] = { x = 100, y = 0, z = 10 },
        width = 2.0,
        color = { r = 0.4, g = 0.9, b = 1.0 },
        alpha = 0.9,
        sag = 4.0,
        segments = segments,
        emissive = true,
    }
end

local function sample_particles(burst)
    return {
        position = { x = 1, y = 2, z = 3 },
        velocity = { x = 0, y = 0, z = 16 },
        spread_angle = 0.5,
        rate = 12.0,
        lifetime = 1.5,
        size_start = 4.0,
        size_end = 1.0,
        color_start = { r = 0.9, g = 0.7, b = 0.3 },
        color_end = { r = 0.4, g = 0.3, b = 0.2 },
        alpha = 0.8,
        gravity = -20.0,
        burst_count = burst,
    }
end

local function sample_bone_additive_particles()
    local p = sample_particles(0)
    p.position = nil
    p.anchor = { actor = 0x14, bone = "Weapon", local_offset = { x = 0, y = 0, z = 4 } }
    p.rate = 24.0
    p.additive = true
    p.emit_radius = 12.0
    return p
end

function on_init()
    run_all_id = script.register_function("P2a_RunAll", {}, "text")
    bad_id = script.register_function("P2a_BadInputs", {}, "text")
    clear_id = script.register_function("P2a_Clear", {}, "text")
    trap_id = script.register_function("P2a_TrapAfterAlloc", {}, "int")
    perm_id = script.register_function("P2a_ProbePerm", {{ name = "which", kind = "text" }}, "text")
end

function on_call(id, args, _ctx)
    if id == run_all_id then
        local ok, err = weather.set_layer(storm_spec("dust"), {
            fog_start = 250.0,
            fog_end = 2500.0,
            fog_color = { r = 0.8, g = 0.55, b = 0.3 },
            wind_vector = { x = 120.0, y = -40.0, z = 0.0 },
            precipitation = {
                kind = "sandstorm",
                density = 0.8,
                speed = 1.4,
                tint = { r = 0.85, g = 0.65, b = 0.4 },
            },
        })
        assert(ok, err and err.message)
        local st, st_err = weather.get_state()
        assert(st, st_err and st_err.message)
        assert(weather.trigger_lightning({ x = 50, y = 60, z = 400 }, 1.5, { r = 0.7, g = 1.0, b = 0.8 }))

        assert(vfx.draw_beam(sample_beam(4)))
        local rope = assert(vfx.set_rope(nil, sample_beam(6)))
        local rope2 = assert(vfx.set_rope(rope, sample_beam(8)))
        assert(mod_scope.token(rope2) == mod_scope.token(rope))
        light_h = assert(vfx.spawn_dynamic_light(sample_light(2500.0)))
        assert(vfx.update_light(light_h, sample_bone_light(3200.0)))
        local emitter = assert(vfx.spawn_particle_emitter(sample_particles(0)))
        assert(vfx.update_particle_emitter(emitter, sample_bone_additive_particles()))
        assert(vfx.burst_particles(sample_particles(16)))
        assert(vfx.spawn_decal({
            position = { x = 0, y = 0, z = 0 },
            normal = { x = 0, y = 0, z = 1 },
            size = 16.0,
            rotation = 0.25,
            color = { r = 0.2, g = 0.8, b = 0.3 },
            alpha = 0.75,
            texture = "assets/textures/scorch.dds",
            lifetime_secs = 12.0,
        }))
        assert(vfx.set_post_process_layer(storm_spec("dust-grade"), {
            vignette_intensity = 0.35,
            chromatic_aberration = 0.15,
            saturation = 0.85,
        }))
        local mesh = assert(vfx.spawn_mesh_instance({
            asset = "assets/meshes/beacon.glb",
            transform = { translation = { x = 5, y = 6, z = 7 }, scale = 1.0 },
            tint = { r = 0.6, g = 0.9, b = 0.6 },
            visible = true,
        }))
        assert(vfx.update_mesh_instance(mesh, { translation = { x = 8, y = 9, z = 10 }, scale = 1.0 }, false))

        sound_h = assert(audio.play_sound_2d("assets/audio/rad_thunder.wav", 0.9, 1.0))
        assert(audio.update_sound(sound_h, 0.75, 1.35, { x = 12, y = 24, z = 36 }))
        assert(audio.play_sound_3d(0x1234, { x = 10, y = 20, z = 30 }, 0.8, 1.0, 64.0, 1024.0))
        assert(audio.attach_sound_to_ref("assets/audio/dust_wind.wav", 0x14, 0.6, 1.0, 32.0, 512.0, true))
        assert(audio.set_music_layer({
            name = "storm-bed",
            source = "assets/audio/dust_wind.wav",
            priority = 5,
            fade_secs = 2.0,
            loop_audio = true,
            volume = 0.7,
        }))

        local wx_str = if st.current_weather_id ~= nil then ("Some(" .. tostring(st.current_weather_id) .. ")") else "None"
        return string.format(
            "ok:wx=%s:prec=%s:r=%d:l=%d:s=%d",
            wx_str,
            st.effective_precipitation,
            mod_scope.token(rope),
            mod_scope.token(light_h),
            mod_scope.token(sound_h)
        )
    elseif id == bad_id then
        local e_path = err_code(audio.play_sound_2d("assets/../escape.wav", 1.0, 1.0))
        local e_nan = err_code(weather.trigger_lightning({ x = 0/0, y = 0, z = 0 }, 1.0, { r = 1, g = 1, b = 1 }))
        local e_seg = err_code(vfx.draw_beam(sample_beam(0)))
        local e_kind = err_code(audio.stop_sound(light_h))
        local e_glb = err_code(vfx.spawn_mesh_instance({
            asset = "assets/../escape.glb",
            transform = { translation = { x = 0, y = 0, z = 0 }, scale = 1.0 },
            visible = true,
        }))
        local bad_p = sample_particles(0)
        bad_p.emit_radius = -5.0
        local e_rad = err_code(vfx.spawn_particle_emitter(bad_p))
        return e_path .. "|" .. e_nan .. "|" .. e_seg .. "|" .. e_kind .. "|" .. e_glb .. "|" .. e_rad
    elseif id == clear_id then
        local w1 = weather.clear_layer("dust")
        local w2 = weather.clear_layer("dust")
        local p1 = vfx.clear_post_process_layer("dust-grade")
        local m1 = audio.clear_music_layer("storm-bed")
        assert(audio.stop_sound(sound_h))
        local s_stop = err_code(audio.stop_sound(sound_h))
        return string.format("%s:%s:%s:%s:%s", tostring(w1), tostring(w2), tostring(p1), tostring(m1), s_stop)
    elseif id == trap_id then
        weather.set_layer(storm_spec("transient-trap"), { fog_density = 0.9 })
        vfx.spawn_dynamic_light(sample_light(1000.0))
        audio.play_sound_2d("assets/audio/rad_thunder.wav", 1.0, 1.0)
        while true do end
    elseif id == perm_id then
        local which = args[1]
        if which == "weather" then
            return err_code(weather.get_state())
        elseif which == "vfx" then
            return err_code(vfx.draw_beam(sample_beam(2)))
        elseif which == "audio" then
            return err_code(audio.play_sound_2d("assets/audio/rad_thunder.wav", 1.0, 1.0))
        end
    end
    error("unknown function")
end

function on_shutdown()
    local w = err_code(weather.set_layer(storm_spec("during-shutdown"), {}))
    local l = err_code(vfx.spawn_dynamic_light(sample_light(500.0)))
    pcall(function() storage.set("shutdown_guard", w .. "|" .. l) end)
end
