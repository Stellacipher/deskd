# Theme Hooks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace deskd's built-in theming of Zed, Alacritty, rofi, swaync and GTK 3 with scripts that users put in a folder.

**Architecture:** A new `hooks.rs` in `deskd-look` runs the scripts. `theme::switch` calls it last. `deskd import` moves old keys in `themes.toml`. Five example scripts do what deskd did.

**Tech Stack:** Rust as in the workspace, POSIX `sh` and GNU `sed` for the examples.

**Spec:** `docs/superpowers/specs/2026-12-28-theme-hooks-design.md`

## Global Constraints

- Hooks are the executable files in `~/.config/deskd/hooks/theme.d` (`paths.config`), run one at a time in order of name. Hidden and non-executable files are skipped.
- Variables: `DESKD_THEME`, `DESKD_MODE` (`light` or `dark`), and `DESKD_EXTRA_` plus each key of `extra` in capitals.
- 10 seconds for each hook, then its whole process group is killed.
- A hook that fails never undoes or stops a switch.
- Built in: Hyprland, Waybar, the wallpaper and `gsettings` `color-scheme`. The bell and notification panel keep using swaync.
- No new dependencies outside the workspace's. `deskd` must still not load GTK.
- Work on a branch, `theme-hooks`. End commit messages with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.
- Tests never touch the real home or run the real `systemctl`, `nautilus` or `swaync-client`.

## Review Focus

- `themes.toml` has a mistake while updating: the other settings are still imported, and `config check` names the mistake. Task 3.
- `themes.toml` is a link into a dotfiles repo: it stays a link after moving over. Task 3.
- A hook starts an app in the background and exits: the switch doesn't wait for the app. Task 1.
- A Zed theme's name has `&`, `/` or `|` in it: it is written as it is. Task 2.
- `gtk-3.0/settings.ini` is the user's own file, not a link: the example doesn't replace it. Task 2.

### Task 1: Run hooks

**Files:**
- Create: `crates/deskd-look/src/hooks.rs`
- Modify: `crates/deskd-look/src/lib.rs` (`mod hooks;`)

**Interfaces:**
- Produces: `pub(crate) fn run(folder: &Path, variables: &[(String, String)], limit: Duration) -> anyhow::Result<()>` and `pub(crate) const LIMIT: Duration` (10 s). The error is one line that names every hook that failed, like `hooks failed: a (exit status: 3), b (took over 10 s)`.

- [ ] **Step 1: Write failing tests** in `hooks.rs`, with scripts written to a `tempfile` folder:
  - `hooks_run_in_order_with_their_variables`: `b` and `a` each append their name and `$DESKD_THEME` to a file; it holds `a nord\nb nord\n`. A non-executable `c` and an executable `.d` append nothing.
  - `no_folder_means_no_hooks`: `run` is `Ok`.
  - `a_failure_is_named_and_the_rest_run`: `a` exits with 3, `b` has no `#!` line and isn't a program, `c` writes a file. The error contains `a` and `b`, not `c`; the file exists.
  - `a_hook_that_hangs_ends_with_its_children`: the script runs `sleep 60 & echo $! >pid; wait`, with a limit of 300 ms. `run` returns within 5 s, the error contains `took over`, and `/proc/PID` is gone or a zombie within 2 s.
  - `what_a_hook_leaves_running_is_not_waited_for`: the script runs `sleep 3 &` and exits; `run` is `Ok` in under 2 s.
- [ ] **Step 2:** `cargo test -p deskd-look hooks` fails to compile, as `run` is missing.
- [ ] **Step 3: Implement `run`.** Start each with `process_group(0)`, stdin and stdout null, and stderr inherited, so that it lands in the journal. Remove inherited variables that start with `DESKD_EXTRA_` before setting `variables`. Poll `try_wait` every 20 ms; at the limit, `rustix::process::kill_process_group` with `KILL`, then `wait`.
- [ ] **Step 4:** `cargo test -p deskd-look hooks` passes.
- [ ] **Step 5:** Commit: `Run the user's scripts from a folder`.

### Task 2: The example scripts

**Files:**
- Create: `examples/hooks/theme.d/{zed,alacritty,rofi,swaync,gtk}`, mode 755, `#!/bin/sh`, `set -eu`, with a comment that says what each needs
- Test: `crates/deskd-look/tests/examples.rs`

**Interfaces:**
- Consumes: only the variables in Global Constraints.
- Produces: the five files, which Task 4 copies.

All use `${XDG_CONFIG_HOME:-$HOME/.config}`, below as `$config`.

| Script | Behavior |
|---|---|
| `zed` | Exits with 0 without `DESKD_EXTRA_ZED` or `zed/settings.json`. Changes the first `"theme": "..."` |
| `alacritty` | Copies `alacritty/PALETTE.toml` over `alacritty/theme.toml` through a `mktemp` file in the same folder and `mv`. PALETTE is `${DESKD_EXTRA_PALETTE:-$DESKD_THEME}`. Fails if it is missing, and leaves `theme.toml` |
| `rofi` | `rofi/theme.rasi` becomes a link to `PALETTE.rasi`. Fails if that is missing, and leaves the link |
| `swaync` | `timeout 2 swaync-client -rs` |
| `gtk` | Links `gtk-3.0/settings.ini` to `settings-MODE.ini` if that exists and `settings.ini` is a link or missing. Then `systemctl --user reset-failed` and `restart` for `xdg-desktop-portal-gtk.service`, and `nautilus -q` if `pgrep -x nautilus` finds it. These three may fail |

The edit in `zed`, which the table doesn't settle:

```sh
name=$(printf '%s' "$DESKD_EXTRA_ZED" | sed 's/[\\&|]/\\&/g')
sed -i --follow-symlinks \
    "0,/\"theme\"/s|\(\"theme\"[[:space:]]*:[[:space:]]*\)\"[^\"]*\"|\1\"$name\"|" "$file"
```

- [ ] **Step 1: Write failing tests** that run each script with a temporary `HOME`, no `XDG_CONFIG_HOME`, and a `PATH` whose first folder has stand-ins that log their arguments for `systemctl`, `nautilus`, `pgrep`, `swaync-client` and `timeout`:
  - `zed_keeps_everything_else`: `{\n  // "mine"\n  "theme" : "One Dark",\n  "x": "One Dark"\n}` with `Nord` changes only the value of `theme`. `{}` and `{"theme": {"light": "a"}}` stay as they are.
  - `zed_takes_odd_names`: `A & B/C|D` is written as it is.
  - `alacritty_and_rofi_use_the_palette`: with and without `DESKD_EXTRA_PALETTE`; a missing file fails and changes nothing.
  - `swaync_reloads`: the log has `timeout 2 swaync-client -rs`.
  - `gtk_follows_the_mode`: the link is `settings-light.ini`; the log has both `systemctl` calls, and `nautilus -q` only if `pgrep` succeeds.
  - `gtk_leaves_a_file_of_the_users_own`: a regular `settings.ini` keeps its text.
- [ ] **Step 2:** `cargo test -p deskd-look --test examples` fails, as the scripts are missing.
- [ ] **Step 3:** Write the scripts.
- [ ] **Step 4:** The same command passes. If `shellcheck` is installed, it has no complaints.
- [ ] **Step 5:** Commit: `Add example hooks for apps that follow the theme`.

### Task 3: Switch with hooks, and move old settings over

**Files:**
- Modify: `crates/deskd-look/src/theme.rs`, `crates/deskd-look/src/old.rs`
- Test: both files' tests, and `crates/deskd-look/tests/menus.rs`

**Interfaces:**
- Consumes: `hooks::run`, `hooks::LIMIT`.
- Produces: `Theme { label: String, mode: Mode, extra: BTreeMap<String, String> }`, with `extra` optional in the file.

- [ ] **Step 1: Write failing tests.**
  - `theme.rs`, `mistakes_in_the_list_are_named`: also a key `a-b` in `extra`, and `zed` with `Zed`. Each message contains the theme's name and the key.
  - `theme.rs`, `a_theme_needs_no_other_apps`: with only `colors-a.css` and `themes.toml`, and no Hyprland, the switch works. No folder `alacritty`, `rofi` or `zed` appears and a regular `gtk-3.0/settings.ini` keeps its text. If the unit test would run real programs, put this in `tests/menus.rs`, which has stand-ins.
  - `old.rs`, `old_keys_move_to_extra`: `# mine\n[a]\nlabel = "A"\nmode = "dark"\nzed = "X" # why\npalette = "p"\n\n[b]\nlabel = "B"\nmode = "dark"\nzed = "old"\n[b.extra]\nzed = "new"\n`. Afterwards `a.extra` is `palette = "p"`, `zed = "X"`; `b.extra.zed` is `new`; `# mine` is still there; `import` returned `Themes`. A second `import` returns nothing and the file is byte for byte the same.
  - `old.rs`, `a_linked_list_stays_a_link`.
  - `old.rs`, `a_mistake_in_the_themes_stops_no_other_import`: `themes.toml` is `[a`, and `waybar/appearance.conf` is still imported.
  - `old.rs`, `takes_everything_once`: the palette and Zed name are now in `extra`.
  - `tests/menus.rs`: add a hook that writes its variables to a file. After the switch it holds `rose-pine dark Z Rosé Pine`, and the log has no `swaync-client`, `nautilus` or portal. Replace the missing `alacritty/day.toml` by a missing `waybar/colors-day.css`. Then a hook that exits with 1: the menu shows its name, and the theme in use is the new one.
- [ ] **Step 2:** `cargo test -p deskd-look` fails on these. The menu tests run through `scripts/test-headless.sh`.
- [ ] **Step 3: Change `theme.rs`.** Drop `palette`, `zed`, `set_zed_theme`, `with_zed_theme`, and the Alacritty, rofi, GTK 3, swaync, portal and Nautilus steps of `switch`. Check the keys of `extra` in `themes()`. Run the hooks after the wallpaper, Hyprland and Waybar, even if one of those failed. If several things failed, the error has all of them.
- [ ] **Step 4: Change `old.rs`.** Add `fn move_to_extra(paths: &Paths) -> Result<bool>`, called first in `import`. It reads the old keys with a private struct that allows unknown keys and writes with one `config::edit_tables`. A file that can't be parsed counts as nothing to move. `themes(&str)` writes `[NAME.extra]`.
- [ ] **Step 5:** `cargo test --workspace`, `scripts/test-headless.sh` and `cargo clippy --workspace --all-targets -- -D warnings` pass. `grep -rniE "zed|rofi|nautilus|gtk-3|alacritty" crates/deskd-look/src` finds nothing but `old.rs`'s keys.
- [ ] **Step 6:** Commit: `Leave the themes of apps to hooks`.

### Task 4: Explain it, and move this desktop over

**Files:**
- Modify: `README.md`, `scripts/install.sh`

- [ ] **Step 1: README.** Update `themes.toml` in Settings: it only needs `waybar/colors-NAME.css` and `hypr/themes/NAME.lua`, and has `[nord.extra]`. Add a section "Theme hooks" with the folder, the variables, the 10 seconds, that hooks can run more than once for a theme, a short script, and `cp examples/hooks/theme.d/zed ~/.config/deskd/hooks/theme.d/`.
- [ ] **Step 2: `install.sh`.** After "Settings", name the examples that aren't in `${XDG_CONFIG_HOME:-$HOME/.config}/deskd/hooks/theme.d`, with the command to copy one. Print nothing if all are there. `bash -n scripts/install.sh` passes.
- [ ] **Step 3:** Commit: `Explain theme hooks`.
- [ ] **Step 4: This desktop.** Copy `~/.config/deskd/themes.toml` to the scratchpad. Copy the five scripts to `~/.config/deskd/hooks/theme.d`, without replacing any that are there. Run `scripts/install.sh`, which also restarts the daemon.
- [ ] **Step 5: Check it.** `deskd config check` names nothing. Note the theme in use, run `deskd theme nord`, and see that Zed's setting is `Nord Dark`, `alacritty/theme.toml` equals `nord.toml`, and `rofi/theme.rasi` leads to `nord.rasi`. Switch back to the noted theme and check the same.
