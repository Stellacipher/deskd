-- Applies the display settings that deskd writes from ~/.config/deskd/display.toml.
-- The same folder as deskd uses, which ignores relative paths.
local STATE = (os.getenv("XDG_STATE_HOME") or ""):match("^/.*") or os.getenv("HOME") .. "/.local/state"
local CONF = STATE .. "/deskd/hypr/monitors.conf"
local POSITIONS = {
    ["auto"] = true, ["auto-left"] = true, ["auto-right"] = true, ["auto-up"] = true, ["auto-down"] = true,
}

local function split(line)
    local fields = {}
    for field in (line .. "\t"):gmatch("([^\t]*)\t") do
        fields[#fields + 1] = field
    end
    return fields
end

-- Returns nil for a malformed line, so it cannot break the config.
local function parse(line)
    local f = split(line)
    if #f ~= 7 or f[1] == "" or not POSITIONS[f[3]] then return nil end
    if f[2] ~= "preferred" and not f[2]:match("^%d+x%d+@%d+%.?%d*$") then return nil end
    local scale = tonumber(f[4])
    if not scale or scale <= 0 then return nil end
    if not f[5]:match("^[0-3]$") or not f[6]:match("^[0-2]$") then return nil end
    return {
        output    = f[1],
        mode      = f[2],
        position  = f[3],
        scale     = scale,
        transform = tonumber(f[5]),
        vrr       = tonumber(f[6]),
        mirror    = f[7] ~= "" and f[7] or nil,
    }
end

local file = io.open(CONF)
if file then
    for line in file:lines() do
        local rule = parse(line)
        if rule then pcall(hl.monitor, rule) end
    end
    file:close()
end

-- A display turned off in the menu stays off until a reload. Reload if the
-- others get unplugged, so that one display is always lit.
hl.on("monitor.removed", function()
    hl.timer(function()
        for _, monitor in ipairs(hl.get_monitors()) do
            if monitor.name ~= "FALLBACK" then return end
        end
        hl.exec_cmd("hyprctl reload")
    end, { timeout = 1000, type = "oneshot" })
end)
