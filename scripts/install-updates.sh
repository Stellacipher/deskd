#!/usr/bin/env bash
# Install what the updates menu needs as root to hold and install packages. Without it
# the menu only lists updates. Running it again updates it.
set -euo pipefail

if (($#)); then
    echo "usage: $0" >&2
    exit 2
fi
if ((EUID == 0)); then
    echo "Run this as yourself. It asks for sudo." >&2
    exit 2
fi

cd "$(dirname "$(readlink -f "$0")")/.."
echo "This installs, with sudo:"
echo "  /usr/local/libexec/deskd-updates, which the menu runs as root after asking for a password"
if command -v dnf5 >/dev/null; then
    echo "  settings for dnf5-automatic, which stays off until the menu switches it on"
elif command -v pacman >/dev/null; then
    echo "  a file for held packages, and a line in /etc/pacman.conf that includes it"
fi

sudo install -D -m 0755 system/deskd-updates /usr/local/libexec/deskd-updates
if command -v dnf5 >/dev/null; then
    sudo install -D -m 0644 system/automatic-updates.conf \
        /etc/systemd/system/dnf5-automatic.service.d/automatic-updates.conf
    if [[ ! -e /etc/dnf/automatic.conf ]]; then
        sudo install -D -m 0644 system/dnf-automatic.conf /etc/dnf/automatic.conf
    fi
    sudo systemctl daemon-reload
fi
if command -v pacman >/dev/null && ! command -v apt-get >/dev/null; then
    include="Include = /etc/pacman.d/deskd-holds.conf"
    [[ -e /etc/pacman.d/deskd-holds.conf ]] ||
        printf '[options]\n' | sudo tee /etc/pacman.d/deskd-holds.conf >/dev/null
    if ! grep -qxF "$include" /etc/pacman.conf; then
        sudo cp -p --no-clobber /etc/pacman.conf /etc/pacman.conf.before-deskd
        sudo sed -i "0,/^\[options\]/s||&\n$include|" /etc/pacman.conf
    fi
    command -v checkupdates >/dev/null || echo "To check for updates, also install pacman-contrib."
fi
echo "Done. The updates menu can install and hold packages now."
