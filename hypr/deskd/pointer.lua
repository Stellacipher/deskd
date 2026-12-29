-- Applies the mouse and trackpad settings that deskd writes from
-- ~/.config/deskd/pointer.toml. Returns whether Hyprland accepted them; deskd runs
-- this file again after each change.
-- The same folder as deskd uses, which ignores relative paths.
local STATE = (os.getenv("XDG_STATE_HOME") or ""):match("^/.*") or os.getenv("HOME") .. "/.local/state"
local CONF = STATE .. "/deskd/hypr/pointer.conf"

-- The defaults, repeated in deskd. Numbers go from 0.1 to 10.
local values = {
    mouse_sensitivity    = 1.0,
    mouse_scroll         = 1.0,
    trackpad_sensitivity = 1.0,
    trackpad_scroll      = 0.3,
    natural_scroll       = false,
    tap_to_click         = false,
}
local trackpads = {}

local function parse(line)
    local name, text = line:match("^([%w_]+)\t(.+)$")
    if name == "trackpad" then
        trackpads[#trackpads + 1] = text
    elseif type(values[name]) == "boolean" then
        if text == "on" or text == "off" then values[name] = text == "on" end
    elseif values[name] then
        local number = tonumber(text)
        if number and number >= 0.1 and number <= 10 then values[name] = number end
    end
end

-- Hyprland takes -1 to 1, so 0.1 becomes -1, 1 becomes 0 and 10 becomes 1.
local function sensitivity(value)
    return math.max(-1, math.min(1, math.log(value) / math.log(10)))
end

local file = io.open(CONF)
if file then
    for line in file:lines() do parse(line) end
    file:close()
end

local accepted = pcall(hl.config, {
    input = {
        sensitivity   = sensitivity(values.mouse_sensitivity),
        scroll_factor = values.mouse_scroll,
        touchpad = {
            scroll_factor  = values.trackpad_scroll,
            natural_scroll = values.natural_scroll,
            tap_to_click   = values.tap_to_click,
        },
    },
})

-- input.sensitivity covers every device, so each trackpad needs its own.
for _, name in ipairs(trackpads) do
    accepted = pcall(hl.device, {
        name        = name,
        sensitivity = sensitivity(values.trackpad_sensitivity),
    }) and accepted
end

return accepted
