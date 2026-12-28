# Theme hooks: apps follow the theme through the user's own scripts

Status: approved on 2026-12-28.

## Why

Switching a theme edits Zed's settings, links rofi's theme, copies Alacritty's, reloads
swaync and restarts Nautilus. That is one person's setup, built into a repo that others
should be able to use. Without Alacritty's palette file a switch even fails, and it
replaces `gtk-3.0/settings.ini` with a link to a file that others don't have. Users
should be able to add any app without changing deskd.

## Goals

- A switch only touches Hyprland, Waybar, the wallpaper and the desktop's light or dark
  setting. deskd has no code for the themes of other apps.
- Any app can follow the theme through a script, without a rebuild.
- A script that fails or hangs can't stop the desktop from switching.
- Existing `themes.toml` files keep working after an update.

## Non-goals

- Hooks for anything but themes. Others can get a folder next to `theme.d` later.
- The menus that open `alacritty -e` (disk, clamav). That is a choice of terminal, not a theme.
- Hyprland and Waybar. They are what deskd is for, and its own menus read Waybar's colors.
  `gsettings` for light or dark stays too, as it is the standard way to tell apps.
- The bell and the notification panel, which use swaync. They are features, not themes.
- Other parts that assume Jake's setup, listed at the end. They get their own designs.

## Approaches

1. **Scripts in a folder (picked).** Works for any app and each script can be shared.
   Users write some shell.
2. **Rules in TOML** ("link this", "replace this key"). No scripting, but deskd would
   have to know every file format and way to reload.
3. **One `on_theme` command.** Smallest, but everything ends up in one script.

This bends a goal of the first design, "`.config` holds settings, not code". Here the
code is the user's own, and deskd works without any.

## Design

**Settings.** A theme gets an optional table `extra` of text values. `zed` and
`palette` are no longer keys of their own.

```toml
[nord]
label = "Nord"
mode = "dark"
[nord.extra]
zed = "Nord Dark"
```

Keys may have letters, digits and `_`. Other keys, and two that differ only in case,
are mistakes that `deskd config check` names.

**Running.** `theme::switch` runs the executable files in
`~/.config/deskd/hooks/theme.d` last, after the desktop has changed, one at a time in
order of name. Hidden files and files that aren't executable are skipped. No folder
means no hooks. The menu, `deskd theme NAME` and edits to `look.toml` all go through
`theme::switch`. A change of wallpaper alone runs no hooks.

Hooks can run more than once for a theme, so they have to be repeatable.

| Variable | Holds |
|---|---|
| `DESKD_THEME` | The name, `nord` |
| `DESKD_MODE` | `light` or `dark` |
| `DESKD_EXTRA_*` | Each key of `extra` in capitals, `DESKD_EXTRA_ZED` |

`DESKD_EXTRA_*` variables that deskd itself inherited are removed first.

**Failures.** Each hook gets 10 seconds. Then it is killed with everything it
started in its process group. The other hooks still run. `switch` returns the failures by
name at the end, so they show where other problems with a switch do: in the menu, on
the command line or as a notification. The theme stays switched.

**Moving over.** `deskd import`, which `install.sh` and the daemon run, moves `zed` and
`palette` into `extra` and keeps the rest of the file, comments included. A key already
in `extra` wins. The import of the older `hypr/themes/list` writes `extra` directly.

**Examples.** `examples/hooks/theme.d` has five scripts, which do what deskd does today:

| Script | Does |
|---|---|
| `zed` | Changes the theme in Zed's settings to `extra.zed` |
| `alacritty`, `rofi` | Use the files named by `extra.palette`, or else by the theme |
| `swaync` | Reloads its style |
| `gtk` | Links GTK 3's `settings.ini` for light or dark, restarts the file chooser's portal, and quits Nautilus if it runs, so that it reads the new colors |

deskd doesn't install them by itself: `install.sh` names those that aren't there and
says how to copy them. The README explains hooks.

On Jake's desktop the five are copied as part of this work, so that nothing stops
following the theme.

## Tests

- Hooks get the right variables, in order; one that isn't executable is skipped.
- One that fails or hangs is named, its child processes end, and the rest still run.
- A switch works without any files for other apps, and leaves `gtk-3.0/settings.ini` alone.
- Moving over keeps comments, runs once and leaves `extra` alone.
- The five examples run against a temporary home, with stand-in programs. Zed's keeps comments and leaves a
  light and dark pair alone, as now.

## Left to the builder

How the timeout is done, names in the code, and the wording of messages.

## Later: other parts that assume Jake's setup

- Updates need `/usr/local/libexec/update-holds`, and tell users to run the dotfiles'
  `bootstrap.sh`, which they don't have.
- The control panel's Apps always opens rofi; the disk and virus menus always open Alacritty.
- The README and `install.sh` mention the dotfiles.
- `old.rs` imports the settings of the scripts that came before.
