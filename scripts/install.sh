#!/usr/bin/env bash
# Build deskd, install it for this user, bring its settings up to date and start it.
# Running it again updates it.
#
# Usage: install.sh [--system]
#   --system  first install the packages it needs and what updates need as root, with
#             sudo and dnf
set -euo pipefail

if (($# > 1)) || [[ -n ${1:-} && $1 != --system ]]; then
    echo "usage: $0 [--system]" >&2
    exit 2
fi
if ((EUID == 0)); then
    echo "Run this as yourself, not as root. It asks for sudo if it needs it." >&2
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

if [[ ${1:-} == --system ]]; then
    log "Packages"
    sudo dnf install -y --skip-unavailable gcc pkgconf-pkg-config gtk4-devel gtk4-layer-shell-devel \
        SwayNotificationCenter libnotify playerctl brightnessctl wireplumber \
        pulseaudio-utils curl alacritty rofi ncdu clamav dnf5-plugin-automatic

    log "What the updates menu needs as root"
    sudo install -D -m 0755 system/update-holds /usr/local/libexec/update-holds
    sudo install -D -m 0644 system/automatic-updates.conf \
        /etc/systemd/system/dnf5-automatic.service.d/automatic-updates.conf
    # The menu switches automatic updates on, not this.
    if [[ ! -e /etc/dnf/automatic.conf ]]; then
        sudo install -D -m 0644 system/dnf-automatic.conf /etc/dnf/automatic.conf
    fi
    sudo systemctl daemon-reload
fi

log "What deskd needs"
command -v cargo >/dev/null || fail "Rust is missing; install it from https://rustup.rs"
command -v cc >/dev/null && pkg-config --exists gtk4 gtk4-layer-shell-0 ||
    fail "A C compiler or GTK's build files are missing; run: $0 --system"
missing=()
for program in pkexec playerctl swaync-client wpctl pactl brightnessctl notify-send \
    curl setpriv dnf5 flatpak ncdu clamscan; do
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
if [[ ! -x /usr/local/libexec/update-holds ]]; then
    note "Updates can't be installed from the menu yet; run: $0 --system"
fi

log "Building and installing"
cargo install --path crates/deskd --locked --root "$HOME/.cargo"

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
if command -v dnf5 >/dev/null; then
    systemctl --user enable update-notify.service
    systemctl --user enable --now update-notify.path
fi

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
