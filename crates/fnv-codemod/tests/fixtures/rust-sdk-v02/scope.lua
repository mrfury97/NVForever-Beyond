-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Lua twin of the rust-sdk-v02 fixture: same functions, same result text.
local clear_id, release_id, trap_id

local function outcome(value, err, ok)
    if err ~= nil then
        return "err:" .. err.code .. ":" .. err.message
    end
    return ok(value)
end

function on_init()
    clear_id = script.register_function("Scope_Clear", {{name = "name", kind = "text"}}, "text")
    release_id = script.register_function("Scope_Release", {
        {name = "token", kind = "int"},
        {name = "kind", kind = "text"}
    }, "text")
    trap_id = script.register_function("Scope_Trap", {}, "int")
end

function on_call(id, args, context)
    if id == clear_id then
        local changed, err = mod_scope.clear_layer(args[1])
        return outcome(changed, err, function(v) return "ok:" .. tostring(v) end)
    elseif id == release_id then
        local handle = mod_scope.handle(args[1], args[2])
        assert(mod_scope.token(handle) == args[1] and mod_scope.kind(handle) == args[2])
        local done, err = mod_scope.release_handle(handle)
        return outcome(done, err, function() return "ok" end)
    elseif id == trap_id then
        while true do end
    end
    error("unknown function ID")
end
