-- Tests for monitors.lua, with a stub in place of Hyprland.
-- Run: luajit hypr/tests/monitors_test.lua
local here = arg[0]:match("^(.*)/") or "."
package.path = here .. "/../?.lua;" .. package.path

local dir = io.popen("mktemp -d"):read("l")
os.execute("mkdir -p " .. dir .. "/.local/state/deskd/hypr " .. dir .. "/other/deskd/hypr")
local real_getenv = os.getenv
local state_home
os.getenv = function(name)
    if name == "XDG_STATE_HOME" then return state_home end
    return name == "HOME" and dir or real_getenv(name)
end

local rules, removed, connected, commands

local function put(path, conf)
    os.remove(path)
    if conf then
        local file = io.open(path, "w")
        file:write(conf)
        file:close()
    end
end

local function load(conf)
    rules, connected, commands = {}, {}, {}
    hl = {
        monitor = function(rule)
            if rule.output == "BAD" then error("rejected") end
            rules[#rules + 1] = rule
        end,
        on = function(_, callback) removed = callback end,
        timer = function(callback) callback() end,
        get_monitors = function() return connected end,
        exec_cmd = function(command) commands[#commands + 1] = command end,
    }
    put(dir .. "/.local/state/deskd/hypr/monitors.conf", conf)
    package.loaded["deskd.monitors"] = nil
    require("deskd.monitors")
end

local function equal(got, want)
    if got ~= want then error(("got %s, want %s"):format(got, want), 2) end
end

local tests = {}

function tests.missing_file()
    load(nil)
    equal(#rules, 0)
end

function tests.applies_saved_rule()
    load("# note\ndesc:Dell U27\t2560x1440@59.95\tauto-left\t1.25\t1\t2\teDP-1\n")
    equal(#rules, 1)
    equal(rules[1].output, "desc:Dell U27")
    equal(rules[1].mode, "2560x1440@59.95")
    equal(rules[1].position, "auto-left")
    equal(rules[1].scale, 1.25)
    equal(rules[1].transform, 1)
    equal(rules[1].vrr, 2)
    equal(rules[1].mirror, "eDP-1")
end

function tests.empty_mirror_is_left_out()
    load("DP-1\tpreferred\tauto\t1\t0\t0\t\n")
    equal(rules[1].mirror, nil)
end

function tests.skips_bad_lines()
    load("nonsense\n"
        .. "\tpreferred\tauto\t1\t0\t0\t\n"
        .. "DP-1\thuge\tauto\t1\t0\t0\t\n"
        .. "DP-1\tpreferred\tnowhere\t1\t0\t0\t\n"
        .. "DP-1\tpreferred\tauto\t0\t0\t0\t\n"
        .. "DP-1\tpreferred\tauto\t1\t9\t0\t\n"
        .. "DP-1\tpreferred\tauto\t1\t0\tx\t\n"
        .. "BAD\tpreferred\tauto\t1\t0\t0\t\n"
        .. "DP-2\tpreferred\tauto\t1\t0\t0\t\n")
    equal(#rules, 1)
    equal(rules[1].output, "DP-2")
end

function tests.reloads_when_no_display_is_left()
    load(nil)
    connected = { { name = "eDP-1" } }
    removed()
    equal(#commands, 0)
    connected = { { name = "FALLBACK" } }
    removed()
    equal(commands[1], "hyprctl reload")
end

function tests.follows_xdg_state_home()
    put(dir .. "/other/deskd/hypr/monitors.conf", "DP-2\tpreferred\tauto\t2\t0\t0\t\n")
    state_home = dir .. "/other"
    load(nil)
    equal(rules[1].output, "DP-2")
    state_home = "relative"
    load(nil)
    state_home = nil
    equal(#rules, 0)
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
