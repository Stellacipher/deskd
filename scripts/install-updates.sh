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
if command -v pacman >/dev/null && ! command -v apt-get >/dev/null; then
    is_arch=1
    echo "  a file for held packages, and a line in /etc/pacman.conf that includes it"
else
    is_arch=
    echo "  a timer for automatic updates, which stays off until the menu switches it on"
fi

sudo install -D -m 0755 system/deskd-updates /usr/local/libexec/deskd-updates
if [[ ! $is_arch ]]; then
    for unit in deskd-updates.service deskd-updates.timer; do
        sudo install -D -m 0644 "system/$unit" "/etc/systemd/system/$unit"
    done
    sudo systemctl daemon-reload
    # Before, deskd used dnf5-automatic, with a file that also updated Flatpaks.
    if systemctl is-enabled --quiet dnf5-automatic.timer 2>/dev/null; then
        echo "Automatic updates are on, so deskd-updates.timer takes over from dnf5-automatic.timer"
        sudo systemctl enable --now deskd-updates.timer
        sudo systemctl disable --now dnf5-automatic.timer
    fi
    old=/etc/systemd/system/dnf5-automatic.service.d/automatic-updates.conf
    sum=423067c760181e1c8db93baef2c95cff3b76805d40530fb87be39f80e92cbd98
    if [[ -e $old ]]; then
        if sha256sum --quiet --check <<<"$sum  $old" >/dev/null 2>&1; then
            sudo rm "$old"
            sudo systemctl daemon-reload
        else
            echo "$old isn't needed any more, but has changes, so it stays"
        fi
    fi
else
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
