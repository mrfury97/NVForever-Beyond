function on_init()
    local sp = hud_overlay.world_to_screen({ x = 100.0, y = 200.0, z = 50.0 })
    assert(sp ~= nil and sp.on_screen, "world_to_screen expected on_screen")

    local rect = assert(hud_overlay.draw_rect({
        x = 0.05, y = 0.05, w = 0.25, h = 0.12,
        fill = { r = 0.05, g = 0.08, b = 0.12, a = 0.8 },
        border_width = 2.0,
        border_color = { r = 1.0, g = 0.78, b = 0.2, a = 1.0 },
        z_order = 1,
    }))
    assert(hud_overlay.update_rect(rect, {
        x = 0.05, y = 0.05, w = 0.28, h = 0.12,
        fill = { r = 0.05, g = 0.08, b = 0.12, a = 0.85 },
        border_width = 2.0,
        border_color = { r = 1.0, g = 0.78, b = 0.2, a = 1.0 },
        z_order = 1,
    }))

    local bar = assert(hud_overlay.draw_bar({
        x = 0.06, y = 0.11, w = 0.22, h = 0.03,
        value = 0.75,
        fill = { r = 0.2, g = 0.9, b = 0.4, a = 1.0 },
        bg = { r = 0.1, g = 0.1, b = 0.1, a = 0.8 },
        border_color = { r = 1.0, g = 0.85, b = 0.3, a = 1.0 },
        label = "SHIELD 75%",
        z_order = 2,
    }))
    assert(hud_overlay.update_bar(bar, {
        x = 0.06, y = 0.11, w = 0.22, h = 0.03,
        value = 0.85,
        fill = { r = 0.2, g = 0.9, b = 0.4, a = 1.0 },
        bg = { r = 0.1, g = 0.1, b = 0.1, a = 0.8 },
        border_color = { r = 1.0, g = 0.85, b = 0.3, a = 1.0 },
        label = "SHIELD 85%",
        z_order = 2,
    }))

    local text = assert(hud_overlay.draw_text({
        x = 0.06, y = 0.06,
        text = "PARRY ACTIVE",
        font_size = 20.0,
        color = { r = 1.0, g = 0.9, b = 0.5, a = 1.0 },
        align = "left",
        shadow = true,
        z_order = 3,
        ttl_secs = 30.0,
    }))
    assert(hud_overlay.update_text(text, {
        x = 0.06, y = 0.06,
        text = "PARRY READY",
        font_size = 20.0,
        color = { r = 1.0, g = 0.9, b = 0.5, a = 1.0 },
        align = "left",
        shadow = true,
        z_order = 3,
        ttl_secs = 30.0,
    }))

    assert(hud_overlay.draw_icon({
        asset = "assets/emblem.png",
        x = 0.27, y = 0.06, w = 0.04, h = 0.06,
        tint = { r = 1.0, g = 1.0, b = 1.0, a = 1.0 },
        z_order = 4,
    }))

    local radial = assert(hud_overlay.draw_radial_menu({
        center_x = 0.5, center_y = 0.5,
        inner_radius = 0.06, outer_radius = 0.20,
        entries = {
            { id = "parry", label = "Parry Stance", color = { r = 0.15, g = 0.35, b = 0.55, a = 0.85 } },
            { id = "plasma", label = "Arc Bolt", color = { r = 0.55, g = 0.25, b = 0.15, a = 0.85 } },
        },
        z_order = 10,
    }))

    assert(events_v02.subscribe("radial-select"))
    assert(nvf.combat.on_pre_damage(function(ev)
        if ev.is_headshot then
            return { scale = 1.0, flat_delta = 0.0, cancel = true, reflect_to_attacker = 12.0 }
        else
            return { scale = 0.5, flat_delta = -5.0, cancel = false, reflect_to_attacker = 10.0 }
        end
    end))

    assert(nvf.combat.spawn_projectile({
        visual = "procedural:sphere",
        origin = { x = 0.0, y = 120.0, z = 80.0 },
        direction = { x = 0.0, y = 1.0, z = 0.2 },
        speed = 600.0,
        gravity_scale = 0.5,
        homing_turn_rate = 0.0,
        max_bounces = 2,
        damage = 40.0,
        shooter = 0x14,
        impact_radius = 120.0,
        impact_color = { r = 0.2, g = 0.9, b = 1.0, a = 1.0 },
        lifetime_secs = 6.0,
    }))

    mod_scope.release_handle(radial)
end

function on_event_v02(kind, data)
    if kind == "radial-select" then
        log.info("radial:" .. tostring(data.handle) .. ":" .. data.entry_id)
    end
end
