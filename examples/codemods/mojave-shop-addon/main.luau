-- Mojave Shop Add-on (Luau, api = "0.3", v1.0.0)
-- Depends on mojave-economy-core (^1.0), invokes cross-mod RPCs across WIT,
-- subscribes to economy.market_tick, and renders a 2D HUD telemetry panel.

local core_version = "unknown"
local export_count = 0
local quoted_subtotal = "0"
local quoted_total = "0"
local topic_count = 0
local last_market = "waiting..."

local topic_text_handle = nil
local bar_handle = nil

local function build_hud()
    -- Top-right telemetry panel (normalized 0..1 coordinates)
    hud_overlay.draw_rect({
        x = 0.54,
        y = 0.04,
        w = 0.43,
        h = 0.22,
        fill = { r = 0.05, g = 0.08, b = 0.07, a = 0.86 },
        border_width = 2.0,
        border_color = { r = 0.96, g = 0.72, b = 0.24, a = 0.95 },
        z_order = 10,
    })

    hud_overlay.draw_text({
        x = 0.555,
        y = 0.055,
        text = "MOD-INTEROP 0.3  [LUAU -> LUAU]",
        font_size = 15,
        color = { r = 0.98, g = 0.78, b = 0.28, a = 1.0 },
        shadow = true,
        z_order = 11,
    })

    hud_overlay.draw_text({
        x = 0.555,
        y = 0.095,
        text = "Dep: mojave-economy-core v" .. core_version .. " (" .. tostring(export_count) .. " exports)",
        font_size = 13,
        color = { r = 0.85, g = 0.95, b = 0.88, a = 1.0 },
        shadow = true,
        z_order = 11,
    })

    hud_overlay.draw_text({
        x = 0.555,
        y = 0.130,
        text = "RPC quote_price(medkit:3) = " .. quoted_subtotal .. " credits  |  +12% tax = " .. quoted_total .. " credits",
        font_size = 13,
        color = { r = 0.56, g = 0.94, b = 0.72, a = 1.0 },
        shadow = true,
        z_order = 11,
    })

    topic_text_handle = hud_overlay.draw_text({
        x = 0.555,
        y = 0.165,
        text = "Topic economy.market_tick: #" .. tostring(topic_count) .. " (" .. last_market .. ")",
        font_size = 13,
        color = { r = 0.72, g = 0.88, b = 1.0, a = 1.0 },
        shadow = true,
        z_order = 11,
    })

    bar_handle = hud_overlay.draw_bar({
        x = 0.555,
        y = 0.210,
        w = 0.40,
        h = 0.025,
        value = 0.25,
        fill = { r = 0.96, g = 0.72, b = 0.24, a = 0.95 },
        bg = { r = 0.14, g = 0.18, b = 0.16, a = 0.9 },
        border_color = { r = 0.6, g = 0.5, b = 0.25, a = 0.85 },
        label = "LIVE PUB-SUB",
        z_order = 11,
    })
end

function on_init()
    local loaded = mod_interop.list_loaded_mods()
    for _, m in ipairs(loaded) do
        if m.mod_id == "mojave-economy-core" then
            core_version = m.version
        end
    end

    local exports = mod_interop.list_mod_exports("mojave-economy-core")
    export_count = #exports

    local sub, err1 = mod_interop.call_mod("mojave-economy-core", "quote_price", "medkit:3")
    if sub ~= nil then
        quoted_subtotal = sub
        local tot, err2 = mod_interop.call_mod("mojave-economy-core", "apply_tax", sub .. ":12")
        if tot ~= nil then
            quoted_total = tot
        else
            log.warn("apply_tax failed: " .. tostring(err2 and err2.message))
        end
    else
        log.warn("quote_price failed: " .. tostring(err1 and err1.message))
    end

    events_v03.subscribe("interop-topic")
    mod_interop.subscribe_topic("mojave-economy-core", "economy.market_tick")

    build_hud()
    log.info("mojave-shop-addon v1.0.0 ready: quote=" .. quoted_subtotal .. " total=" .. quoted_total)
end

function on_event_v03(ev)
    if ev.kind == "interop-topic" and ev.publisher_mod_id == "mojave-economy-core" and ev.topic == "economy.market_tick" then
        topic_count = topic_count + 1
        last_market = ev.payload
        if topic_text_handle ~= nil then
            hud_overlay.update_text(topic_text_handle, {
                x = 0.555,
                y = 0.165,
                text = "Topic economy.market_tick: #" .. tostring(topic_count) .. " (" .. last_market .. ")",
                font_size = 13,
                color = { r = 0.72, g = 0.88, b = 1.0, a = 1.0 },
                shadow = true,
                z_order = 11,
            })
        end
        if bar_handle ~= nil then
            local fill_frac = math.min(1.0, 0.2 + topic_count * 0.1)
            hud_overlay.update_bar(bar_handle, {
                x = 0.555,
                y = 0.210,
                w = 0.40,
                h = 0.025,
                value = fill_frac,
                fill = { r = 0.96, g = 0.72, b = 0.24, a = 0.95 },
                bg = { r = 0.14, g = 0.18, b = 0.16, a = 0.9 },
                border_color = { r = 0.6, g = 0.5, b = 0.25, a = 0.85 },
                label = "LIVE PUB-SUB",
                z_order = 11,
            })
        end
    end
end
