-- [design] Local host extension over the API 0.3 byte transport.
local function call(op, payload)
    return mod_interop.call_mod(":surface-weather", op, payload)
end

local function number(v)
    assert(type(v) == "number" and math.abs(v) < math.huge, "expected finite number")
    return string.format("%.9g", v)
end

local function xy(v)
    return "[" .. number(v.x) .. "," .. number(v.y) .. "]"
end

local function token(v)
    assert(type(v) == "string" and #v <= 64 and string.match(v, "^[a-zA-Z0-9_.%-]+$"), "invalid key")
    return '"' .. v .. '"'
end

local function write(op, payload)
    local result, err = call(op, payload)
    if result then return true end
    return nil, err
end

local fields = string.split("wetness pool rain exposure mud snow dust runoff flood track", " ")
surface_weather = table.freeze({
    available = function()
        return call("available", "") == "ok"
    end,
    set_layer = function(name, patch)
        local parts = {'"name":' .. token(name)}
        for k, v in pairs(patch) do
            local value
            if k == "material" or k == "mask" then value = token(v)
            elseif k == "wind" or k == "velocity" or k == "center" then value = xy(v)
            elseif k == "flood" then
                assert(type(v) == "boolean", "expected boolean")
                value = tostring(v)
            else value = number(v) end
            table.insert(parts, token(k) .. ":" .. value)
        end
        return write("set", "{" .. table.concat(parts, ",") .. "}")
    end,
    clear_layer = function(name)
        token(name)
        return write("clear", name)
    end,
    impulse = function(pos, radius, strength)
        return write("impulse", '{"position":[' .. number(pos.x) .. "," .. number(pos.y) .. ","
            .. number(pos.z) .. '],"radius":' .. number(radius) .. ',"strength":' .. number(strength) .. "}")
    end,
    sample = function(pos)
        local data, err = call("sample", xy(pos))
        if not data or data == "" then return nil, err end
        local values = string.split(data, ",")
        local result = {}
        for i, k in ipairs(fields) do result[k] = tonumber(values[i]) end
        result.wind = {x = tonumber(values[11]), y = tonumber(values[12])}
        return result
    end,
})
