-- Declares keybinds and applies the changes that deskd writes from ~/.config/deskd/keybinds.toml.
local M = {}

-- The same folder as deskd uses, which ignores relative paths.
local STATE = (os.getenv("XDG_STATE_HOME") or ""):match("^/.*") or os.getenv("HOME") .. "/.local/state"
local CONF = STATE .. "/deskd/hypr/keybinds.conf"
-- What the keybinds menu lists.
local REGISTRY = os.getenv("XDG_RUNTIME_DIR") .. "/hypr-keybinds.json"
local MODS = { ["SUPER"] = true, ["ALT"] = true, ["CTRL + ALT"] = true }
local CAPTURE_MS = 10000

local function split(line)
    local fields = {}
    for field in (line .. "\t"):gmatch("([^\t]*)\t") do
        fields[#fields + 1] = field
    end
    return fields
end

local function has_mod(keys)
    return keys:match("^MOD %+ %S") ~= nil
end

-- Malformed lines are skipped so one bad line cannot break the config.
local function load_changes()
    local changes = { mod = "SUPER", keys = {}, off = {}, custom = {} }
    local file = io.open(CONF)
    if not file then return changes end
    local known = {}
    for line in file:lines() do
        local f = split(line)
        if f[1] == "mod" and #f == 2 and MODS[f[2]] then
            changes.mod = f[2]
        elseif f[1] == "keys" and #f == 3 and has_mod(f[3]) then
            changes.keys[f[2]] = f[3]
        elseif f[1] == "off" and #f == 2 then
            changes.off[f[2]] = true
        elseif f[1] == "custom" and #f == 5 and f[2]:match("^custom%.%d+$") and not known[f[2]]
            and has_mod(f[3]) and f[4] ~= "" and f[5] ~= "" then
            known[f[2]] = true
            table.insert(changes.custom, { id = f[2], keys = f[3], name = f[4], command = f[5] })
        end
    end
    file:close()
    return changes
end

local changes  = load_changes()
local declared = {}
local seen     = {}
local submap   = ""

local function resolve(keys)
    return (keys:gsub("^MOD", changes.mod))
end

-- keys uses MOD for the mod key. Besides Hyprland's options, opts takes
-- readonly (the menu cannot change it) and protected (the menu asks first).
function M.bind(id, name, keys, dispatcher, opts)
    if seen[id] then error("duplicate keybind id: " .. id, 2) end
    seen[id] = true
    opts = opts or {}

    local hypr_opts = { description = name }
    for key, value in pairs(opts) do
        if key ~= "readonly" and key ~= "protected" then hypr_opts[key] = value end
    end

    local changed = not opts.readonly and changes.keys[id]
    if opts.readonly or not changes.off[id] then
        -- An unusable saved combo falls back to the default.
        if not (changed and pcall(hl.bind, resolve(changed), dispatcher, hypr_opts)) then
            hl.bind(resolve(keys), dispatcher, hypr_opts)
        end
    end

    declared[#declared + 1] = {
        id = id, name = name, default = keys, submap = submap,
        readonly = opts.readonly or false, protected = opts.protected or false,
    }
end

function M.define_submap(name, declare)
    hl.define_submap(name, function()
        submap = name
        declare()
        submap = ""
    end)
end

local function json(value)
    if type(value) ~= "string" then return tostring(value) end
    return '"' .. value:gsub('[%c"\\]', function(c) return ("\\u%04x"):format(c:byte()) end) .. '"'
end

local function write_registry()
    local rows = {}
    for _, bind in ipairs(declared) do
        local fields = {}
        for key, value in pairs(bind) do
            fields[#fields + 1] = json(key) .. ":" .. json(value)
        end
        rows[#rows + 1] = "{" .. table.concat(fields, ",") .. "}"
    end
    local file = io.open(REGISTRY .. ".tmp", "w")
    if not file then return end
    file:write("[", table.concat(rows, ",\n"), "]\n")
    file:close()
    os.rename(REGISTRY .. ".tmp", REGISTRY)
end

-- Call once, after every bind is declared.
function M.finish()
    write_registry()
    for _, c in ipairs(changes.custom) do
        pcall(M.bind, c.id, c.name, c.keys, hl.dsp.exec_cmd(c.command))
    end
    -- Normal binds do not fire in this submap, so the keybinds menu gets the keys.
    hl.define_submap("capture", function()
        hl.bind("F24", hl.dsp.no_op())
    end)
end

local session = 0

function M.release()
    session = session + 1
    if hl.get_current_submap() == "capture" then
        hl.dispatch(hl.dsp.submap("reset"))
    end
end

-- The timer restores normal binds even if deskd crashes.
function M.capture()
    session = session + 1
    local mine = session
    hl.timer(function()
        if mine == session then M.release() end
    end, { timeout = CAPTURE_MS, type = "oneshot" })
    hl.dispatch(hl.dsp.submap("capture"))
end

return M
