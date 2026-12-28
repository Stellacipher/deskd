#!/usr/bin/env bash
# Build deskd, install it for this user, take over old settings and start it.
# Running it again updates it.
#
# Usage: install.sh [--system]
#   --system  first install the packages it needs, with sudo and dnf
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
        pulseaudio-utils curl alacritty ncdu clamav
fi

log "What deskd needs"
command -v cargo >/dev/null || fail "Rust is missing; install it from https://rustup.rs"
command -v cc >/dev/null && pkg-config --exists gtk4 gtk4-layer-shell-0 ||
    fail "A C compiler or GTK's build files are missing; run: $0 --system"
missing=()
for program in pkexec playerctl swaync-client wpctl pactl brightnessctl notify-send \
    curl setpriv alacritty dnf5 flatpak ncdu clamscan; do
    command -v "$program" >/dev/null || missing+=("$program")
done
if ((${#missing[@]})); then
    note "Some menus or keys won't work without: ${missing[*]}"
fi
if [[ ! -x /usr/local/libexec/update-holds ]]; then
    note "Updates can't be installed from the menu without update-holds;"
    note "the dotfiles' bootstrap.sh --system installs it"
fi

log "Building and installing"
cargo install --path crates/deskd --locked --root "$HOME/.cargo"

log "Services"
for unit in "$UNIT" "$BATTERY.service" "$BATTERY.timer"; do
    install -D -m 0644 "systemd/$unit" "$HOME/.local/share/systemd/user/$unit"
done
systemctl --user daemon-reload
if grep -qsF "$UNIT" "${XDG_CONFIG_HOME:-$HOME/.config}/hypr/hyprland.lua"; then
    note "hyprland.lua starts it at login"
else
    systemctl --user enable "$UNIT"
fi
systemctl --user enable "$BATTERY.timer"
systemctl --user restart "$BATTERY.timer" # does nothing without a battery

log "Settings"
# The old one would complain about settings that it doesn't know yet.
systemctl --user stop "$UNIT" 2>/dev/null || true
"$DESKD" import | sed 's/^/    /' || note "Old settings weren't taken over"
"$DESKD" config check || note "Fix these; until then deskd uses defaults for them"

hooks=${XDG_CONFIG_HOME:-$HOME/.config}/deskd/hooks/theme.d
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
