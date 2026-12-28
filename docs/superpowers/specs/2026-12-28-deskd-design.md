# deskd: the desktop's menus and background jobs as one Rust program

Status: draft, waiting for approval.

## Why

The menus, bar fields, notifications and timers are about 65 files in Python,
Bash and CSS, spread over `waybar/scripts`, `hypr/scripts`, `rofi/menus` and
`system`. They find each other by path, start each other as processes, and keep
settings in several formats. Moving one menu means editing paths elsewhere, and
both process leaks fixed so far came from scripts starting scripts.

Jake wants this centralized, in Rust, with each menu and background job as its
own crate, and settings in TOML files under `~/.config`. Better performance is
welcome too.

## What to expect from performance

Measured on 2026-12-28: 24 processes, 88 MB (51 MB of it the popup app) and
0.77% of one core. There is little to gain in CPU. Memory and startup time should
drop; phase 1 measures how much. Waybar needs one running process per custom bar
field, so about 8 small ones remain.

## Goals

- One program and one repo. `.config` holds settings, not code.
- A menu or job is added by writing one crate and listing it in one place.
- Every setting can be changed by editing TOML, or from the menus, with the same result.
- Nothing outside the window code knows where on the screen a menu sits.
- The desktop keeps working at every step of the move.

## Non-goals

- Replacing Waybar, swaync, Hyprland, hyprlock or the rofi app launcher.
- New features or a new look during the move. Menu positions other than the top
  come after it.
- Plugins loaded at run time (see Approaches).

It has failed if a crash can take away the way back from a bad display setting or
the low-battery suspend, or if a mistake in a TOML file leaves the desktop without menus.

## Approaches

1. **One program, crates chosen at build time (picked).** Each crate exposes its
   menus and jobs; the main program lists them. The compiler checks everything.
   Adding a crate needs a rebuild. Turning one on or off is a TOML setting.
2. **One program per menu.** Crashes stay separate, but each open menu would load
   GTK again (slow to open), and Back, themes and focus would need messages
   between programs. This is the sprawl again, in Rust.
3. **Plugins loaded at run time.** Adding one needs no rebuild, but Rust has no
   stable format for these, so every plugin must be rebuilt with the main program
   anyway.

## Layout

Repo: `~/repos/deskd`, a Cargo workspace like bward's (edition 2024, `crates/deskd-*`).

| Crate | Holds | Replaces |
|---|---|---|
| `deskd` | The program: commands, list of crates, daemon | `hyprbar.py`, `overlay.sh`, `restart.sh` |
| `deskd-core` | `Menu` and `Job` traits, config loading and saving, running commands, Hyprland requests, cleaning untrusted text. No GTK | `plain_text.py`, `hypr_ipc.py`, `field-lib.sh` |
| `deskd-ui` | Window and its position, rows, lists, search, held keys, Back, styles | `barpopup.py`, `menu_popup.py`, shared CSS |
| `deskd-control` | Control panel and Settings | `control_popup.py` |
| `deskd-look` | Appearance, Theme and Wallpaper menus; theme switching | `appearance*`, `theme_popup`, `wallpaper_popup`, `toggle-theme.sh`, `set-wallpaper.sh`, `resolve-backgrounds.sh` |
| `deskd-pointer` | Mouse & trackpad | `pointer*` |
| `deskd-display` | Displays, and the process that undoes a change | `display*` |
| `deskd-keybinds` | Keybinds | `keybinds*` |
| `deskd-audio` | Sound menu; volume, mute and mic keys | `audio*`, `volume-osd.sh`, `mute-toggle.sh` |
| `deskd-wifi` | Wi-Fi | `wifi_popup` |
| `deskd-bluetooth` | Bluetooth | `bluetooth_popup` |
| `deskd-power` | Power and battery usage menus; battery log and warnings; brightness keys | `power*`, `usage_popup`, `battery-log.py`, `battery-notify.sh`, `brightness-osd.sh` |
| `deskd-system` | Memory and CPU menus; CPU bar field | `system_popup`, `sysstats`, `process_*`, `cpu.sh` |
| `deskd-updates` | Updates menu and notifications | `updates*` |
| `deskd-calendar` | Calendar; clock bar field | `calendar_popup`, `clock-field.sh` |
| `deskd-weather` | Weather menu, bar field and lock screen line | `weather_popup`, `weather-field.sh`, `lock-weather.sh` |
| `deskd-media` | Media bar fields and buttons, now-playing line, notification bell | `media-*.sh`, `lock-nowplaying.sh`, `swaync-*.sh` |
| `deskd-disk` | Disk | `disk.sh` |
| `deskd-clamav` | ClamAV | `clamav.sh` |
| `deskd-bar` | Showing the bar over fullscreen windows | `fullscreen-bar.py` |

Small helpers without a home of their own (`terminal-here.py`, `lock-greet.sh`)
become commands in `deskd`. `menu.sh` (the rofi launcher) stays. The helpers of the
rofi menus (`_back.sh`, `_style.sh`, `_sort.py`) go with the last of those menus.

Inside each crate, the part that reads and changes the system is separate from the
GTK part, so it can be tested without a screen, as the Python modules are now.

## The two traits

```rust
pub trait Menu {
    const NAME: &'static str;            // "pointer": the command, TOML file and link name
    type Config: DeserializeOwned + Default;
    fn build(ctx: &Context, config: Self::Config) -> Self;
    fn content(&mut self, card: &Card);
    fn opened(&mut self) {}
    fn closed(&mut self) {}
    fn config_changed(&mut self, config: Self::Config) {}
}

pub trait Job {
    const NAME: &'static str;
    type Config: DeserializeOwned + Default;
    fn run(ctx: &Context, config: Self::Config) -> Result<()>;
}
```

A sketch; phase 1 settles the details. Each crate has a `register` function, and
`crates/deskd/src/registry.rs` is the one list of them.

## Commands

Since the trial, `deskd` is a small command without GTK, because loading GTK took longer
than opening a menu. It asks the daemon over a socket, `$XDG_RUNTIME_DIR/deskd.sock`, and
starts `deskd-menus` for whatever needs the menus. Both come from the `deskd` crate, and
`deskd.service` is still the only service for the menus.

- `deskd daemon`: keeps the menus ready. A systemd user service that restarts on failure.
- `deskd toggle NAME`, `deskd open NAME`: from Waybar and the keybinds.
- `deskd bar clock|weather|cpu|media|bell`: prints a bar field's JSON as it changes.
- `deskd run battery-log|battery-warn|update-notify`: one job, from its systemd unit.
- `deskd volume up`, `deskd brightness down`, `deskd theme NAME`, ...: one action.
- `deskd config check`: names the file, line and problem.

The low-battery suspend, the display undo and the timer jobs run as **their own
processes** of the same program, so a crash in the menus can't stop them.
`update-holds.sh` stays as it is: it runs as root and should remain tiny and separate.

## Menu position

The Python code assumes the top edge in many places: the window anchors, the gap for
the bar, the slide direction, the rounded corners, the missing border and the space
left for lists. In `deskd-ui` one type, `Edge`, decides all of these, and the
stylesheet gets it as a class on the card.

- `edge` in `look.toml`: `top`, `bottom`, `left`, `right` or `center` (floating).
- Where along the edge a menu sits (`start`, `center`, `end`) is a default of the menu
  that its own TOML can override.
- The gap comes from the space the bar really takes on that edge, or 0 without a bar there.
- Phase 1 builds this but supports and tests `top` only. Other values give a clear
  message until they are finished, after the move.

## Settings

```
~/.config/deskd/
  config.toml       which menus are on, control panel links, weather location, bar over fullscreen
  look.toml         menu position, text size, spacing, corners, opacity, animation, theme, wallpapers
  themes.toml       replaces hypr/themes/list
  pointer.toml  display.toml  keybinds.toml
  style.css         optional, loaded last, to change anything about the look
```

```toml
# look.toml
theme = "onedark"

[text]
size = 18            # also sets the font size of GTK apps

[menus]
edge = "top"
row_spacing = 7
corners = 12
opacity = 95
animation = "normal" # off, fast, normal, slow
```

- Every key is optional; a missing file means defaults.
- Saving a file applies it at once, without a restart.
- A mistake keeps the last good settings and shows a notification with file and line.
  If there are none yet, as at login, that file's defaults are used.
- Menus change only the key concerned, so comments and order survive.
- Caches, logs and the current notification state go in `~/.cache` and `~/.local/state`.
- Themes keep their color files; the palette still comes from `waybar/colors.css`.

**Hyprland** applies display, pointer and keybind settings when it starts, before
deskd runs, and its Lua files read simple tab-separated files. deskd writes those
from the TOML into `~/.local/state/deskd/hypr/`, and the Lua files change only
their path. If deskd is broken, Hyprland still has the last good settings.

## Libraries

`gtk4` 0.11, `gtk4-layer-shell` 0.9, `serde`, `toml`, `toml_edit`, `clap`, `jiff`,
`anyhow`, `tracing`. D-Bus (Bluetooth, NetworkManager, login, notifications) goes
through GIO, which gtk4 brings along, so there is no tokio. `pactl`, `dnf`,
`flatpak` and `playerctl` are still run as commands. A small Hyprland client of our own:
it is 33 lines today, and the `hyprland` crate was last updated in 2025-09.

Building needs `gtk4-devel` and `gtk4-layer-shell-devel` (not installed yet).

Linking `gtk4-layer-shell` directly should end the `LD_PRELOAD` restart in
`barpopup.py`; phase 1 confirms it.

## Order of work

Old and new run side by side. Each menu switches over by changing the command that
opens it, and its Python version is deleted only after Jake has used the new one.
Until both sides are ported, Back and links cross over through D-Bus.

1. **Trial.** Workspace, core, ui, daemon, TOML with live reload, Mouse & trackpad.
   Measure memory, startup, time to open, and rebuild time against Python.
   **Stop here and decide** whether to go on.
2. **Shell of the UI.** Control panel, Settings, Appearance, Theme, Wallpaper,
   Calendar, Weather, bar over fullscreen.
3. **System menus.** Memory, CPU, Sound, Power, battery usage, Displays.
4. **Hard ones.** Wi-Fi, Bluetooth, Keybinds, Updates. These have the most ways to fail.
5. **Background.** Bar fields, battery jobs, volume and brightness keys, lock screen lines.
6. **Finish.** Disk and ClamAV as menus, remove the old scripts, bootstrap.sh, README.

**Changed after the trial:** the bar fields, keys, lock screen lines and the bar over
fullscreen came first. Next are the battery jobs, then phase 2, then the other menus with
Wi-Fi and Bluetooth last. GTK keeps its default renderer.

**Done:** all menus are in deskd, and nothing starts the old ones anymore. The old files
stay in `~/.config` until Jake has used the new menus on the real machine. `battery-notify.sh`
still warns about the battery there, until its replacement has been compared with it.
A menu's settings file has the menu's name, and only menus with settings have one.

Settings are converted once, by the phase that moves them. Each phase gets its own plan.

## Testing

- The 166 Python tests and the shell tests are the specification: each is ported
  with its module, before the old one goes.
- Menus are driven off-screen in a headless Weston with stand-in commands, checking keys,
  Back, sizes 12-22 and, after the theme bug, real pixel colors in every theme.
- Undo of a display change, closing mid-change and failed saves are tested with real processes.
- Whatever can only be tried on the real machine (pairing, joining Wi-Fi, installing
  updates, suspending) is listed at the end of each phase for Jake to try.

## Risks

- **Slower tweaking.** Styles and settings still apply without a build; behavior changes
  need one. Phase 1 measures the wait.
- **Two versions for a while.** No new features in a Python menu once its port starts.
- **Wi-Fi.** The current menu uses the libnm library. Going through D-Bus instead means
  building the connection settings ourselves.
- **One crash closes every menu.** The service restarts it, and the safety jobs are separate.

## Who decided what

Jake: Rust; a crate per menu and job; TOML in `.config`; the name; menus not tied to the top.
Proposed here, open to change: crates chosen at build time; small related pieces sharing a
crate; GIO instead of tokio; `~/repos/deskd`; the trial with a stop after it.
