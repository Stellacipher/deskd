# deskd

The menus and bar fields of a Hyprland desktop as one Rust program. It replaces a set
of Python and Bash scripts step by step. So far it has the control panel, Settings,
Appearance, Theme, Wallpaper, Mouse & trackpad, Calendar and Weather menus, the bar
fields, the volume and brightness keys, two lock screen lines, the battery jobs and the
bar over fullscreen windows. See the [design](docs/superpowers/specs/2026-12-28-deskd-design.md)
and the [trial's results](docs/trial-results.md).

## Install

Building needs `gtk4-devel` and `gtk4-layer-shell-devel`.

```sh
cargo install --path crates/deskd --locked
install -Dm644 systemd/deskd.service ~/.local/share/systemd/user/deskd.service
systemctl --user daemon-reload
systemctl --user enable --now deskd
deskd toggle pointer
```

The daemon takes over the old scripts' settings when it starts; `deskd import` does the
same. `hypr/pointer.lua` has to read `~/.local/state/deskd/hypr/pointer.conf`.
After installing a new build: `systemctl --user restart deskd`.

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
| `deskd run battery-log`, `deskd run battery-warn [--dry-run]` | systemd timers, every minute |
| `deskd battery-report [DAYS]` | which programs used the battery |
| `deskd config check`, `deskd import` | settings |

They use `systemctl`, `playerctl`, `swaync-client`, `wpctl`, `brightnessctl`, `notify-send`, `busctl`,
`curl` and `setpriv`.

## Settings

Files in `~/.config/deskd` apply when saved. Every key is optional, and these are the
defaults. `deskd config check` names mistakes.

```toml
# config.toml
[weather]
location = ""         # a city or airport code; empty: guessed from the IP address
[bar]
over_fullscreen = true  # the pointer at the top edge shows the bar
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
# themes.toml: needs waybar/colors-NAME.css, hypr/themes/NAME.lua, and PALETTE.toml and
# PALETTE.rasi for Alacritty and rofi
[nord]
label = "Nord"
mode = "dark"         # or light
zed = "Nord Dark"     # optional
palette = "nord"      # optional: the name, if not the theme's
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
| `deskd-system`, `deskd-media` | Bar fields |
| `deskd-testing` | Drives menus in tests, with stand-in programs and Hyprland |
| `deskd-audio` | Volume keys |
| `deskd-power` | Battery warnings and log, brightness keys |

- `cargo test --workspace`, and `scripts/test-headless.sh` for the tests that need a
  display (needs `weston`).
- `cargo clippy --workspace --all-targets -- -D warnings`
- `scripts/measure.py` compares with the Python popups.

To add a menu: write a crate with a type that implements `deskd_ui::menu::Menu`, and
name it in `crates/deskd/src/menus/registry.rs`.
