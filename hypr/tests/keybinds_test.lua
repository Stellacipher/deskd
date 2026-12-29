-- Tests for keybinds.lua, with a stub in place of Hyprland.
-- Run: luajit hypr/tests/keybinds_test.lua
local here = arg[0]:match("^(.*)/") or "."
package.path = here .. "/../?.lua;" .. package.path

local dir = io.popen("mktemp -d"):read("l")
os.execute("mkdir -p " .. dir .. "/.local/state/deskd/hypr " .. dir .. "/other/deskd/hypr")
local real_getenv = os.getenv
local state_home
os.getenv = function(name)
    if name == "XDG_STATE_HOME" then return state_home end
    return (name == "HOME" or name == "XDG_RUNTIME_DIR") and dir or real_getenv(name)
end

local live, current, timer

local function put(path, conf)
    os.remove(path)
    if conf then
        local file = io.open(path, "w")
        file:write(conf)
        file:close()
    end
end

local function load(conf)
    live, current = {}, ""
    hl = {
        bind = function(keys, dispatcher, opts)
            if keys:match("BADKEY") then error("unknown key") end
            live[#live + 1] = { keys = keys, run = dispatcher, opts = opts or {} }
        end,
        define_submap = function(_, declare) declare() end,
        get_current_submap = function() return current end,
        dispatch = function(name) current = name == "reset" and "" or name end,
        timer = function(callback) timer = callback end,
        dsp = {
            exec_cmd = function(command) return command end,
            no_op = function() return "no_op" end,
            submap = function(name) return name end,
        },
    }
    put(dir .. "/.local/state/deskd/hypr/keybinds.conf", conf)
    package.loaded["deskd.keybinds"] = nil
    return require("deskd.keybinds")
end

local function equal(got, want)
    if got ~= want then error(("got %s, want %s"):format(got, want), 2) end
end

local tests = {}

function tests.defaults_and_options()
    local k = load("")
    k.bind("apps.x", "X", "MOD + X", "run", { locked = true, protected = true })
    equal(live[1].keys, "SUPER + X")
    equal(live[1].opts.description, "X")
    equal(live[1].opts.locked, true)
    equal(live[1].opts.protected, nil)
end

function tests.applies_changes_and_follows_mod()
    local k = load("mod\tCTRL + ALT\nkeys\ta.x\tMOD + SHIFT + G\noff\ta.y\n")
    k.bind("a.x", "X", "MOD + X", "x")
    k.bind("a.y", "Y", "MOD + Y", "y")
    k.bind("a.z", "Z", "XF86AudioMute", "z")
    equal(#live, 2)
    equal(live[1].keys, "CTRL + ALT + SHIFT + G")
    equal(live[2].keys, "XF86AudioMute")
end

function tests.skips_bad_lines()
    local k = load("# note\n\nmod\tCTRL\nkeys\ta.x\tSHIFT + G\nkeys\ta.x\nnonsense\noff\tno.such\n"
        .. "custom\tcustom.1\tG\tName\tcmd\nkeys\ta.y\tMOD + J\n")
    k.bind("a.x", "X", "MOD + X", "x")
    k.bind("a.y", "Y", "MOD + Y", "y")
    k.finish()
    equal(live[1].keys, "SUPER + X")
    equal(live[2].keys, "SUPER + J")
    equal(#live, 3)
end

function tests.unusable_combo_falls_back()
    local k = load("keys\ta.x\tMOD + BADKEY\n")
    k.bind("a.x", "X", "MOD + X", "x")
    equal(live[1].keys, "SUPER + X")
end

function tests.readonly_ignores_changes()
    local k = load("keys\ta.x\tMOD + G\noff\ta.x\n")
    k.bind("a.x", "X", "MOD + X", "x", { readonly = true })
    equal(live[1].keys, "SUPER + X")
end

function tests.custom_commands()
    local k = load("custom\tcustom.1\tMOD + M\tMusic\tplay it\ncustom\tcustom.2\tMOD + N\tOff\tno\noff\tcustom.2\n")
    k.finish()
    equal(#live, 2)
    equal(live[1].keys, "SUPER + M")
    equal(live[1].run, "play it")
end

function tests.duplicate_id_is_an_error()
    local k = load("")
    k.bind("a.x", "X", "MOD + X", "x")
    equal(pcall(k.bind, "a.x", "X", "MOD + Y", "x"), false)
end

function tests.registry()
    local k = load("keys\ta.x\tMOD + G\n")
    k.bind("a.x", 'Say "hi"', "MOD + X", "x")
    k.define_submap("resize", function() k.bind("a.y", "Y", "h", "y", { readonly = true }) end)
    k.finish()
    local text = io.open(dir .. "/hypr-keybinds.json"):read("a")
    for _, part in ipairs({ '"default":"MOD + X"', '"name":"Say \\u0022hi\\u0022"',
                            '"submap":"resize"', '"readonly":true' }) do
        if not text:find(part, 1, true) then error("missing " .. part) end
    end
end

function tests.capture_times_out_once()
    local k = load("")
    k.capture()
    equal(current, "capture")
    local old = timer
    k.release()
    equal(current, "")
    k.capture()
    old()
    equal(current, "capture")
    timer()
    equal(current, "")
end

function tests.follows_xdg_state_home()
    put(dir .. "/other/deskd/hypr/keybinds.conf", "keys\ta.x\tMOD + G\n")
    state_home = dir .. "/other"
    load("").bind("a.x", "X", "MOD + X", "x")
    equal(live[1].keys, "SUPER + G")
    state_home = "relative"
    load("").bind("a.x", "X", "MOD + X", "x")
    state_home = nil
    equal(live[1].keys, "SUPER + X")
end

local failed = 0
for name, test in pairs(tests) do
    local ok, problem = pcall(test)
    if not ok then
        failed = failed + 1
        print("FAIL " .. name .. ": " .. tostring(problem))
    end
end
os.execute("rm -r " .. dir)
print(failed == 0 and "OK" or failed .. " failed")
os.exit(failed == 0)
