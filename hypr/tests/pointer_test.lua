-- Tests for pointer.lua, with a stub in place of Hyprland.
-- Run: luajit hypr/tests/pointer_test.lua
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

local input, devices, reject

local function put(path, text)
    os.remove(path)
    if text then
        local file = io.open(path, "w")
        file:write(text)
        file:close()
    end
end

local function load(conf)
    input, devices = nil, {}
    hl = {
        config = function(config)
            if reject then error("rejected") end
            input = config.input
        end,
        device = function(spec) devices[#devices + 1] = spec end,
    }
    put(dir .. "/.local/state/deskd/hypr/pointer.conf", conf)
    package.loaded["deskd.pointer"] = nil
    return require("deskd.pointer")
end

local function equal(got, want)
    if type(got) == "number" and type(want) == "number" and math.abs(got - want) < 1e-9 then return end
    if got ~= want then error(("got %s, want %s"):format(tostring(got), tostring(want)), 2) end
end

local function equal_defaults()
    equal(input.sensitivity, 0)
    equal(input.scroll_factor, 1)
    equal(input.touchpad.scroll_factor, 0.3)
    equal(input.touchpad.natural_scroll, false)
    equal(input.touchpad.tap_to_click, false)
end

local tests = {}

function tests.missing_file_uses_defaults()
    equal(load(nil), true)
    equal_defaults()
    equal(#devices, 0)
end

function tests.applies_saved_values()
    load("# note\nmouse_sensitivity\t10.0\nmouse_scroll\t2.5\ntrackpad_sensitivity\t0.1\n"
        .. "trackpad_scroll\t0.5\nnatural_scroll\ton\ntap_to_click\ton\ntrackpad\tpad-a\ntrackpad\tpad-b\n")
    equal(input.sensitivity, 1)
    equal(input.scroll_factor, 2.5)
    equal(input.touchpad.scroll_factor, 0.5)
    equal(input.touchpad.natural_scroll, true)
    equal(input.touchpad.tap_to_click, true)
    equal(#devices, 2)
    equal(devices[1].name, "pad-a")
    equal(devices[1].sensitivity, -1)
    equal(devices[2].name, "pad-b")
end

function tests.mouse_sensitivity_leaves_trackpad_alone()
    load("mouse_sensitivity\t5.0\ntrackpad\tpad\n")
    equal(devices[1].sensitivity, 0)
end

function tests.skips_bad_lines()
    equal(load("nonsense\nmouse_sensitivity\t50\nmouse_scroll\t0\ntrackpad_scroll\tnan\n"
        .. "natural_scroll\tmaybe\ntap_to_click\t1\nunknown\t1.0\ntrackpad\t\n"), true)
    equal_defaults()
    equal(#devices, 0)
end

function tests.rejection_is_reported_not_raised()
    reject = true
    local result = load(nil)
    reject = false
    equal(result, false)
end

function tests.follows_xdg_state_home()
    put(dir .. "/other/deskd/hypr/pointer.conf", "mouse_scroll\t3.0\n")
    state_home = dir .. "/other"
    load("mouse_scroll\t2.0\n")
    equal(input.scroll_factor, 3)
    state_home = "relative"
    load("mouse_scroll\t2.0\n")
    state_home = nil
    equal(input.scroll_factor, 2)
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
