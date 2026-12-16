-- SPDX-License-Identifier: MIT OR Apache-2.0
local add_id

function on_init()
    events.subscribe("game-loaded")
    add_id = script.register_function("HelloScript_Add", {
        {name = "a", kind = "int"},
        {name = "b", kind = "int"}
    }, "int")
end

function on_event(kind, data)
    if kind == "game-loaded" then
        log.info("Hello from Lua")
    end
end

function on_call(id, args, context)
    if id ~= add_id then
        error("unknown function ID")
    end
    local total = args[1] + args[2]
    assert(total >= -2147483648 and total <= 2147483647, "integer overflow")
    local calls = tonumber(storage.get("calls")) or 0
    storage.set("calls", tostring(calls + 1))
    return total
end
