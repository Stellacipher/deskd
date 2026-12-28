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
if ! command -v dnf5 >/dev/null; then
    echo "This only knows dnf5 so far, which isn't here." >&2
    exit 1
fi

cd "$(dirname "$(readlink -f "$0")")/.."
echo "This installs, with sudo:"
echo "  /usr/local/libexec/deskd-updates, which the menu runs as root after asking for a password"
echo "  settings for dnf5-automatic, which stays off until the menu switches it on"

sudo install -D -m 0755 system/deskd-updates /usr/local/libexec/deskd-updates
sudo install -D -m 0644 system/automatic-updates.conf \
    /etc/systemd/system/dnf5-automatic.service.d/automatic-updates.conf
if [[ ! -e /etc/dnf/automatic.conf ]]; then
    sudo install -D -m 0644 system/dnf-automatic.conf /etc/dnf/automatic.conf
fi
sudo systemctl daemon-reload
echo "Done. The updates menu can install and hold packages now."
