-- Mojave Economy Core (Luau, api = "0.3", v1.2.0)
-- Framework mod exporting public pricing RPCs and publishing live market ticks.

local BASE_PRICES = {
    medkit = 60,
    canteen = 20,
    antidote = 50,
    ration = 15,
}

local market_tick = 0
local frame_counter = 0

function on_init()
    mod_interop.export_function("quote_price", "item:qty -> unit_price*qty (credits)")
    mod_interop.export_function("apply_tax", "subtotal:tax_pct -> total_credits")
    events.subscribe("tick")
    log.info("mojave-economy-core v1.2.0 initialized (Luau)")
end

function on_interop_call(_caller, fn_name, payload)
    if fn_name == "quote_price" then
        local item, qty_str = string.match(payload, "^([^:]*):?(.*)$")
        if not item or item == "" then
            item = "medkit"
        end
        local qty = tonumber(qty_str) or 1
        if qty < 1 then
            qty = 1
        end
        local unit = BASE_PRICES[item] or 50
        return tostring(math.floor(unit * qty))
    end
    if fn_name == "apply_tax" then
        local sub_str, tax_str = string.match(payload, "^([^:]*):?(.*)$")
        local subtotal = tonumber(sub_str) or 0
        if subtotal < 0 then
            subtotal = 0
        end
        local tax_pct = tonumber(tax_str) or 10
        if tax_pct < 0 then
            tax_pct = 0
        end
        local total = math.floor(subtotal * (1 + tax_pct / 100) + 0.5)
        return tostring(total)
    end
    return nil, "mojave-economy-core: unknown exported fn " .. tostring(fn_name)
end

function on_event(kind)
    if kind ~= "tick" then
        return
    end
    frame_counter += 1
    if frame_counter == 1 or frame_counter % 15 == 0 then
        market_tick += 1
        local index_pct = 100 + ((market_tick * 3) % 15)
        mod_interop.publish_topic(
            "economy.market_tick",
            "tick=" .. tostring(market_tick) .. ";index=" .. tostring(index_pct) .. "%"
        )
    end
end
