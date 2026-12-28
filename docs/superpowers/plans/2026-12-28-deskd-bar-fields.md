# Step 1 after the trial: bar fields, keys and the fullscreen bar

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Waybar field scripts, the volume and brightness keys, the lock screen lines and `fullscreen-bar.py` with deskd, and switch the old ones off.

**Architecture:** Each field is `deskd bar NAME`, one process that Waybar keeps running, from the small program without GTK. The fullscreen bar is a thread in `deskd.service`, so there is no extra service. Feature crates hold the logic; `deskd-core` gets what they share.

**Tech Stack:** as in the trial, plus `rustix` (inotify, poll, timers, signals) and `jiff`.

**Spec:** `docs/superpowers/specs/2026-12-28-deskd-design.md`. This does its phase 5 first, without the battery jobs, as agreed after the trial.

## Global Constraints

- `deskd` must not load GTK; the existing test guards this.
- Output, classes, notifications and timing match the scripts. The scripts and `swaync-status.test.sh` are the specification.
- A field ends at once when Waybar goes away, and takes its helper (`playerctl`, `swaync-client`) with it. This is the leak the scripts had.
- A field prints only when something changed.
- Old scripts are switched off, not deleted. Deleting them waits until Jake has used the new ones.

## Commands

| Command | Replaces |
|---|---|
| `deskd bar clock`, `weather`, `cpu` | `clock-field.sh`, `weather-field.sh`, `cpu.sh` |
| `deskd bar media-prev`, `media-play`, `media-next`, `media-info` | `media-button.sh`, `media-info.sh` |
| `deskd bar bell` | `swaync-status.sh` |
| `deskd media raise`, `deskd notifications` | `media-raise.sh`, `swaync-toggle.sh` |
| `deskd volume up`, `down`, `mute`; `deskd mic mute` | `volume-osd.sh`, `mute-toggle.sh` |
| `deskd brightness up`, `down` | `brightness-osd.sh` |
| `deskd lock weather`, `now-playing` | `lock-weather.sh`, `lock-nowplaying.sh` |

## Decisions

- **`config.toml` starts with one key**, `[weather] location`. Empty lets wttr.in guess from the IP address. A mistake in it is reported by the daemon, and the weather field keeps the last text.
- **"Bar over fullscreen" keeps its file**, `~/.local/state/fullscreen-bar-off`, until the Settings menu moves.
- **The clock and weather fields still watch the Python popups' marker files**, until those popups move.
- **The bar's state is read from Hyprland** (hidden means level 0 or 1), not remembered, so a restart can't invert it.
- **The clock uses a timer on the wall clock**, so it is right at once after sleep and after changing the time.
- **`playerctl` is started again if it ends.** The scripts stopped until Waybar restarted.

## Review Focus

- Waybar restarts: no field or helper stays behind. Task 1.
- The laptop sleeps past a minute: the clock is right at once. Task 1.
- No network, or wttr.in answers with an error page: the old weather stays. Task 2.
- A song title with quotes, `&`, newlines or wide characters. Task 2.
- The daemon restarts while the bar is hidden: leaving fullscreen shows it. Task 3.

### Task 1: Shared parts and the clock

**Files:** `deskd-core/src/{field,follow,command,settings}.rs`, `deskd-calendar/src/lib.rs`, `deskd/src/main.rs`, `deskd/tests/fields.rs`.

**Produces:** `field::{Field, Printer, end_with_reader, Marker}`, `follow::lines(command) -> Follow`, `command::{output, run, osd}`, `settings::Settings`.

- [x] Failing tests: `the_clock_shows_the_time`, `the_clock_is_active_while_its_popup_is_open`, `a_field_ends_with_its_reader`, `the_helper_ends_with_the_field`
- [x] Implement, run, commit

### Task 2: The other fields, the keys and the lock screen

**Files:** `deskd-{weather,system,media,audio,power}/src/`, tests in each and in `deskd/tests/fields.rs`.

- [x] Failing tests: every case of `swaync-status.test.sh`, `temperatures_pick_a_class`, `usage_and_temperature_pick_a_class`, `titles_are_padded_and_shortened`, `odd_titles_stay_valid_json`, `a_failed_download_keeps_the_old_weather`, `volume_shows_what_wpctl_says`, `muting_sets_the_light`, `brightness_shows_the_percentage`
- [x] Implement, run, commit

### Task 3: The bar over fullscreen windows

**Files:** `deskd-bar/src/lib.rs`, `deskd/src/menus/daemon.rs`.

**Produces:** `deskd_bar::decide(...)`, and `deskd_bar::run(hypr, off_file)` for the daemon's thread.

- [x] Failing tests for the decision: shown without fullscreen, hidden in it, shown at the top edge, hidden below the bar, kept hidden when turned off, no second signal while the first takes effect
- [x] Implement, run, commit

### Task 4: Switch over

**Files, in `~/.config` on `deskd-trial`:** `waybar/config.jsonc`, `hypr/hyprland.lua`, `hypr/hyprlock.conf`, `waybar/scripts/hyprbar/{hyprbar,control_popup}.py`, `deskd/config.toml`.

- [x] Point everything at deskd, start `deskd.service` with the desktop, and take the Python pointer popup and `fullscreen-bar.py` out of use
- [x] Try each field, key and the fullscreen bar in the running session
- [x] Update the README and commit both
