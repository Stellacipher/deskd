#!/usr/bin/env bash
# Build deskd, install it for this user, bring its settings up to date and start it.
# Running it again updates it.
#
# It installs no packages: the README lists those it needs. What the updates menu needs as
# root comes from install-updates.sh.
set -euo pipefail

if (($#)); then
    echo "usage: $0" >&2
    exit 2
fi
if ((EUID == 0)); then
    echo "Run this as yourself, not as root." >&2
    exit 2
fi

cd "$(dirname "$(readlink -f "$0")")/.."
log() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
note() { printf '    %s\n' "$*"; }
fail() { note "$*" >&2; exit 1; }

UNIT=deskd.service
BATTERY=deskd-battery # apart from the daemon, so that it works without it
CARGO_BIN=$HOME/.cargo/bin # where the unit and the desktop's settings expect it
DESKD=$CARGO_BIN/deskd
PATH=$CARGO_BIN:$PATH      # rustup may be newer than this login

log "What deskd needs"
command -v cargo >/dev/null || fail "Rust is missing; install it from https://rustup.rs"
command -v cc >/dev/null && pkg-config --exists gtk4 gtk4-layer-shell-0 ||
    fail "A C compiler or GTK's build files are missing; see Packages in the README"
missing=()
for program in pkexec playerctl wpctl pactl brightnessctl notify-send curl setpriv; do
    command -v "$program" >/dev/null || missing+=("$program")
done
if ((${#missing[@]})); then
    note "Some menus or keys won't work without: ${missing[*]}"
fi
CONFIG=${XDG_CONFIG_HOME:-$HOME/.config}
# The apps that menus open unless config.toml names others.
for app in "terminal alacritty" "launcher rofi"; do
    read -r key program <<<"$app"
    if ! command -v "$program" >/dev/null &&
        ! grep -qsE "^ *$key *=" "$CONFIG/deskd/config.toml"; then
        note "$program is missing; to use another $key, see [apps] in the README"
    fi
done
if [[ ! -x /usr/local/libexec/deskd-updates ]]; then
    note "Updates can't be installed from the menu yet; run: scripts/install-updates.sh"
    if systemctl is-enabled --quiet dnf5-automatic.timer 2>/dev/null; then
        note "Until then dnf5-automatic goes on, but deskd doesn't tell what it did or if it fails"
    fi
fi

log "Building and installing"
cargo install --path crates/deskd --locked --root "$HOME/.cargo"

log "Hyprland's Lua files"
LUA=$HOME/.local/share/deskd/lua
for file in hypr/deskd/*.lua; do
    install -D -m 0644 "$file" "$LUA/deskd/${file##*/}"
done
for name in monitors pointer keybinds; do
    if ! grep -qsF "deskd.$name" "$CONFIG/hypr/hyprland.lua"; then
        note "hyprland.lua doesn't load deskd.$name, which that menu needs; see Hyprland in the README"
    fi
done

log "Services"
# battery-log.timer is only installed: the battery usage menu switches it on.
for unit in "$UNIT" "$BATTERY.service" "$BATTERY.timer" battery-log.service battery-log.timer \
    update-notify.path update-notify.service; do
    install -D -m 0644 "systemd/$unit" "$HOME/.local/share/systemd/user/$unit"
done
systemctl --user daemon-reload
if grep -qsF "$UNIT" "$CONFIG/hypr/hyprland.lua"; then
    note "hyprland.lua starts it at login"
else
    systemctl --user enable "$UNIT"
fi
systemctl --user enable "$BATTERY.timer"
systemctl --user restart "$BATTERY.timer" # does nothing without a battery
systemctl --user enable update-notify.service
systemctl --user enable update-notify.path
systemctl --user restart update-notify.path
for unit in "$UNIT" "$BATTERY".{service,timer} battery-log.{service,timer} update-notify.{path,service}; do
    if [[ -e $CONFIG/systemd/user/$unit ]] &&
        ! cmp -s "systemd/$unit" "$CONFIG/systemd/user/$unit"; then
        note "$CONFIG/systemd/user/$unit is used instead of deskd's, and differs from it"
    fi
done

log "Settings"
# The old one would complain about settings that it doesn't know yet.
systemctl --user stop "$UNIT" 2>/dev/null || true
"$DESKD" config migrate | sed 's/^/    /' || note "Old settings weren't brought up to date"
"$DESKD" config check || note "Fix these; until then deskd uses defaults for them"

hooks=$CONFIG/deskd/hooks/theme.d
unused=()
for example in examples/hooks/theme.d/*; do
    [[ -e $hooks/${example##*/} ]] || unused+=("${example##*/}")
done
if ((${#unused[@]})); then
    note "deskd doesn't change the theme of other apps by itself, as it did before."
    note "There are example hooks for: ${unused[*]}"
    note "To use one: mkdir -p '$hooks' && cp '$PWD/examples/hooks/theme.d/NAME' '$hooks/'"
fi

log "Starting"
if ! systemctl --user show-environment | grep -q '^WAYLAND_DISPLAY='; then
    note "No desktop is running, so it starts at the next login"
    exit 0
fi
systemctl --user restart "$UNIT"
# It ends soon after starting if something is wrong.
sleep 2
systemctl --user is-active --quiet "$UNIT" ||
    fail "It didn't stay up; see: journalctl --user -u deskd"
note "deskd is running; try: deskd toggle control"
