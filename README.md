# deskd

The menus, bar fields and background jobs of a Hyprland desktop as one Rust program.
See the [design](docs/superpowers/specs/2026-12-28-deskd-design.md) and the [trial's results](docs/trial-results.md).

## Install

```sh
scripts/install.sh
scripts/install-updates.sh   # optional, asks for sudo
deskd toggle control
```

This builds deskd into `~/.cargo/bin`, installs its systemd units and starts it. Run it again
to update. It installs no packages, and names what is missing. `install-updates.sh` lets the
updates menu install and hold packages, and update automatically, which needs a helper that
runs as root. Automatic updates stay off until the menu switches them on. Arch has none, and
there and on Tumbleweed an update always takes everything that isn't held.

### Hyprland

The displays, pointer and keybinds menus need Hyprland to load deskd's Lua files, which
`install.sh` puts in `~/.local/share/deskd/lua`. Add this to `~/.config/hypr/hyprland.lua`,
after your own `hl.monitor` and `hl.config`, so that the menus win:

```lua
package.path = os.getenv("HOME") .. "/.local/share/deskd/lua/?.lua;" .. package.path
require("deskd.monitors")
require("deskd.pointer")
```

The keybinds menu lists and changes the binds that are declared through deskd. `MOD` is the key
chosen in the menu:

```lua
local binds = require("deskd.keybinds")
-- An id of your choice, the name in the menu, the default keys, what it does, and options.
binds.bind("apps.terminal", "Terminal", "MOD + Return", hl.dsp.exec_cmd("alacritty"))
binds.bind("apps.keybinds", "Keybinds", "MOD + K",
    hl.dsp.exec_cmd("~/.cargo/bin/deskd toggle keybinds"), { protected = true })
binds.finish() -- once, after the last bind
```

The options are Hyprland's, and `readonly` (the menu can't change it) and `protected` (the menu
asks first). The part of an id before the first dot is its section in the menu. Binds in a submap
go in `binds.define_submap(name, function() ... end)`. Binds made with `hl.bind` still work, but
the menu doesn't show them.

These files read what deskd writes in `~/.local/state/deskd/hypr`, so your settings also apply
while deskd isn't running.

### Packages

deskd needs Hyprland, Waybar, systemd, NetworkManager, BlueZ and PipeWire, Rust from
[rustup](https://rustup.rs), and GTK 4.16 or newer. That leaves out Ubuntu before 26.04.
Debian 13 has no package for Hyprland.

| | To build | To run |
|---|---|---|
| Fedora | `gcc pkgconf-pkg-config gtk4-devel gtk4-layer-shell-devel` | `polkit libnotify playerctl brightnessctl wireplumber pulseaudio-utils curl util-linux` |
| Debian, Ubuntu | `gcc pkg-config libgtk-4-dev libgtk4-layer-shell-dev` | `pkexec libnotify-bin playerctl brightnessctl wireplumber pulseaudio-utils curl` |
| Arch | `gcc pkgconf gtk4 gtk4-layer-shell` | `polkit libnotify playerctl brightnessctl wireplumber libpulse curl` |
| openSUSE Tumbleweed | `gcc pkgconf-pkg-config gtk4-devel gtk4-layer-shell-devel` | `pkexec libnotify-tools playerctl brightnessctl wireplumber pulseaudio-utils curl` |

## Menus

| Name | Holds |
|---|---|
| `control`, `settings` | Links to the others |
| `appearance`, `theme`, `wallpaper` | How the desktop looks |
| `display`, `pointer`, `keybinds`, `audio` | Displays, mouse and trackpad, keys, sound |
| `wifi`, `bluetooth` | Connections, through NetworkManager and BlueZ |
| `power`, `usage` | Battery, power profiles, suspend and so on; what used the battery |
| `cpu`, `memory` | How busy or full, and the processes: type to find one, and end it |
| `disk` | What is full |
| `updates`, `clamav` | Packages, and scans for viruses |
| `calendar`, `weather` | Opened from the bar |

## Commands

| Command | For |
|---|---|
| `deskd toggle MENU`, `deskd open MENU` | Waybar and keybinds |
| `deskd bar clock\|weather\|cpu\|media-prev\|media-play\|media-next\|media-info\|bell` | Waybar fields, with `restart-interval` |
| `deskd volume up\|down\|mute`, `deskd mic mute`, `deskd brightness up\|down` | keys |
| `deskd theme NAME`, `deskd wallpaper desktop\|lockscreen [IMAGE]` | themes and images, as in the menus |
| `deskd wallpaper repair` | before hyprpaper starts |
| `deskd media raise`, `deskd notifications` | clicks in the bar |
| `deskd lock weather\|now-playing` | hyprlock |
| `deskd run battery-log` | `battery-log.timer`, every minute, if the `usage` menu switched it on |
| `deskd run battery-warn [--dry-run]` | `deskd-battery.timer`, every minute |
| `deskd run update-notify` | `update-notify.path`, after automatic updates |
| `deskd battery-report [DAYS]` | which programs used the battery |
| `deskd config check`, `deskd config migrate` | mistakes in settings, and settings of an older deskd |

They use `systemctl`, `systemd-run`, `pkexec`, `playerctl`, `wpctl`, `pactl`, `brightnessctl`,
`notify-send`, `busctl`, `curl` and `setpriv`. Some menus also need a terminal or a power
profile service.

Waybar's modules for these fields need `"return-type": "json"`, and the one for `media-info`
also `"escape": true`: titles come from web pages and files, and could otherwise change how the
bar looks.

These are optional: Alacritty and rofi, or others
under `[apps]` in `config.toml`; swaync for the bell and the notification panel; `clamscan` for
virus scans; `ncdu` to see what fills a disk; and for
updates `dnf5`, `apt`, `pacman` with `pacman-contrib` and `fakeroot`, or `zypper`, and `flatpak`.

`deskd-battery.timer` warns when the battery is down to 20, 15, 10 and 5%, and suspends at 2%.
It doesn't need the daemon, so that no problem with the menus can stop the suspend.

deskd doesn't record which programs use the battery until you switch on "Record battery
usage" in the `usage` menu, under Power. The log stays in `~/.local/state/battery-log`.

Notifications go to whichever program shows them on the desktop. Only the bell in the bar and
the notification panel need swaync.

The logs of updates and virus scans, in `~/.cache/updates` and `~/.cache/clamav`, are deleted
after 30 days.

## Settings

Files in `~/.config/deskd` apply when saved. Every key is optional, and these are the
defaults. `deskd config check` names mistakes.

```toml
# config.toml
[weather]
location = ""         # a city or airport code; empty: guessed from the IP address
[bar]
over_fullscreen = true  # the pointer at the top edge shows the bar
[apps]
terminal = ["alacritty", "-e"]  # what comes before a command: ["foot"], ["kitty"]
launcher = ["rofi", "-show", "combi", "-combi-modes", "drun#run", "-modes", "combi"]
```

```toml
# look.toml
theme = "nord"        # a name in themes.toml; without it, the theme stays as it is
[text]
size = 18             # 12 to 22
[menus]
edge = "top"          # the only one for now
row_spacing = 7       # 2 to 16
corners = 12          # 0 to 30
opacity = 95          # 50 to 100
animation = "normal"  # off, fast, normal, slow
[wallpapers.nord]     # for each theme; without them, the images stay
desktop = "~/Pictures/Wallpapers/a.png"
lockscreen = "~/Pictures/Wallpapers/b.png"
```

```toml
# themes.toml: needs waybar/colors-NAME.css and hypr/themes/NAME.lua
[nord]
label = "Nord"
mode = "dark"         # or light
[nord.extra]          # optional: anything your theme hooks need
zed = "Nord Dark"
```

```toml
# pointer.toml: speeds go from 0.1 to 10
[mouse]
sensitivity = 1.0
scroll = 1.0
[trackpad]
sensitivity = 1.0
scroll = 0.3
natural_scroll = false
tap_to_click = false
```

```toml
# display.toml: by description as in `hyprctl monitors`, or by port
["desc:Dell Inc. U2723QE"]
mode = "preferred"    # or "2560x1440@59.95"
position = "auto"     # or auto-left, auto-right, auto-up, auto-down
scale = 1.0
rotation = 0          # 90, 180 or 270
vrr = "off"           # variable refresh rate: on, or fullscreen for only then
mirror = ""           # the port of a display to copy
```

```toml
# keybinds.toml: only what differs from hyprland.lua
mod = "SUPER"         # or ALT, CTRL + ALT
off = ["window.float"]
[keys]
"apps.files" = "MOD + SHIFT + J"
[custom.1]
keys = "MOD + G"
name = "Notes"
command = "gedit"
```

## Theme hooks

deskd switches Hyprland, Waybar, the wallpaper and the desktop's light or dark setting.
Other apps follow the theme through your own scripts. After each switch, deskd runs the
executable files in `~/.config/deskd/hooks/theme.d`, one at a time in order of name.

| Variable | Holds |
|---|---|
| `DESKD_THEME` | the theme's name in themes.toml, `nord` |
| `DESKD_MODE` | `light` or `dark` |
| `DESKD_EXTRA_*` | each key of the theme's `extra`, in capitals: `DESKD_EXTRA_ZED` |

```sh
#!/bin/sh
# ~/.config/deskd/hooks/theme.d/kitty
ln -sf "themes/$DESKD_THEME.conf" ~/.config/kitty/theme.conf
pkill -USR1 -x kitty || true
```

Make it executable with `chmod +x`; deskd skips files that aren't.

A hook that fails, or takes over 10 seconds and is ended, is named where you switched; the
theme stays switched. Hooks can run more than once for the same theme.

There are examples for Alacritty, GTK 3 with Nautilus, rofi, swaync and Zed. Each says what
it needs. To use one:

```sh
mkdir -p ~/.config/deskd/hooks/theme.d
cp examples/hooks/theme.d/zed ~/.config/deskd/hooks/theme.d/
```

## Development

| Crate | Holds |
|---|---|
| `deskd` | `deskd`, the command, without GTK so that it is quick; and `deskd-menus`, the daemon, with `registry.rs`, the one list of menus |
| `deskd-core` | Settings files, Hyprland requests, text. No GTK |
| `deskd-ui` | Window, position, rows, keys, styles, live reload |
| `deskd-pointer` | Mouse & trackpad: `settings.rs` without GTK, and `menu.rs` |
| `deskd-bar` | The bar over fullscreen windows, a thread of the daemon |
| `deskd-control` | Control panel and Settings |
| `deskd-look` | Appearance, Theme and Wallpaper, and applying edits to look.toml |
| `deskd-calendar`, `deskd-weather` | Bar field and menu |
| `deskd-system` | CPU and Memory, and the CPU field |
| `deskd-media` | Player and bell in the bar |
| `deskd-audio` | Sound, and the volume keys |
| `deskd-power` | Power and battery usage, battery warnings and log, brightness keys |
| `deskd-display` | Displays, and the process that undoes a change |
| `deskd-keybinds` | Keybinds |
| `deskd-updates` | Updates, installing them, and their notifications |
| `deskd-wifi`, `deskd-bluetooth` | A menu each, on `deskd_ui::dbus` |
| `deskd-disk`, `deskd-clamav` | A menu each; the scans |
| `deskd-testing` | Drives menus in tests, with stand-in programs, Hyprland and D-Bus services |

- `cargo test --workspace`, and `scripts/test-headless.sh` for the tests that need a
  display (needs `weston`).
- `for test in hypr/tests/*.lua; do luajit "$test"; done` for the Lua files that Hyprland loads.
- `cargo clippy --workspace --all-targets -- -D warnings`
- `scripts/measure.py` measures the start, the memory and how fast each menu opens.

To add a menu: write a crate with a type that implements `deskd_ui::menu::Menu`, and
name it in `crates/deskd/src/menus/registry.rs`.
