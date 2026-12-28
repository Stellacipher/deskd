#!/usr/bin/env bash
# Try system/deskd-updates with real package managers, in containers. Needs podman and the
# network.
#
# Usage: test-distros.sh [NAME…], of: fedora debian ubuntu arch leap
# tumbleweed
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."
declare -A images=(
    [fedora]=registry.fedoraproject.org/fedora:44
    # Older images, as current ones may have nothing to update.
    [debian]=docker.io/library/debian:12.5
    [ubuntu]=docker.io/library/ubuntu:24.04
    [arch]=docker.io/library/archlinux:latest
    [leap]=registry.opensuse.org/opensuse/leap:15.6
    [tumbleweed]=registry.opensuse.org/opensuse/tumbleweed:latest
)
(($#)) || set -- "${!images[@]}"

# What runs in the container. It needs functions `pending`, which prints names, and
# `version NAME`.
read -r -d '' check <<'END' || true
set -eu
fail() { echo "FAILED: $*"; exit 1; }
updates() {
    # There is no systemd here. An update can bring the real one back.
    rm -f /usr/bin/systemd-run
    printf '%s\n' '#!/bin/sh' 'while [ "${1#--}" != "$1" ]; do shift; done' 'exec "$@"' \
        >/usr/bin/systemd-run
    chmod +x /usr/bin/systemd-run
    bash /repo/system/deskd-updates "$@"
}

prepare
mapfile -t names < <(pending)
echo "${#names[@]} updates"
((${#names[@]} >= 3)) || fail "too few updates to try this with"
held=${names[0]} other=${names[1]} wanted=${names[-1]}
old_held=$(version "$held") old_wanted=$(version "$wanted")
old_other=$(version "$other")
updates hold system "$held" install system "$wanted" >/tmp/log 2>&1 || { tail -20 /tmp/log; fail "install"; }
[[ $(version "$held") == "$old_held" ]] || fail "$held was held, but changed"
[[ $(version "$wanted") != "$old_wanted" ]] || { tail -20 /tmp/log; fail "$wanted wasn't updated"; }

code=0
updates automatic || code=$?
if [[ $(type -P pacman) && ! $(type -P apt-get) ]]; then
    ((code == 90)) || fail "automatic updates gave $code"
    automatic="refused automatic updates"
else
    log=/var/lib/deskd-updates/system.log
    ((code == 0)) && [[ $(tail -1 $log) == "exit status: 0" ]] || { tail -20 $log; fail "automatic updates"; }
    [[ $(version "$held") == "$old_held" ]] || fail "$held was held, but updated automatically"
    [[ $(version "$other") != "$old_other" ]] || fail "$other wasn't updated automatically"
    automatic="updated the rest automatically"
fi

updates release system "$held" >/dev/null
updates install system "$held" >/tmp/log 2>&1 || { tail -20 /tmp/log; fail "install after release"; }
[[ $(version "$held") != "$old_held" ]] || fail "$held was released, but not updated"
code=0; updates install system "$held" remove system "$held" 2>/dev/null || code=$?
((code == 90)) || fail "an odd action gave $code"
echo "held $held, updated $wanted, $automatic, released $held"
END

read -r -d '' fedora <<'END' || true
# The image is current, so go back to the release's own packages.
prepare() { for name in curl audit-libs tzdata sqlite-libs openssl-libs; do
    dnf5 -y --disablerepo=updates downgrade "$name" >/dev/null 2>&1 || true
done; }
pending() { dnf5 -q check-upgrade --json | grep -o '"name": *"[^"]*"' | cut -d'"' -f4 | sort -u; }
version() { rpm -q "$1"; }
END
read -r -d '' debian <<'END' || true
prepare() { apt-get update -qq; }
pending() { apt-get -s upgrade | awk '/^Inst/ {print $2}'; }
version() { dpkg-query -W "$1"; }
END
ubuntu=$debian
read -r -d '' arch <<'END' || true
prepare() {
    pacman -Sy --noconfirm sudo >/dev/null 2>&1
    useradd -m user
    echo "user ALL=(ALL) NOPASSWD: ALL" >/etc/sudoers.d/user
    for _ in 1 2; do su user -c "bash /repo/scripts/install-updates.sh" >/dev/null; done
    (($(grep -c deskd-holds /etc/pacman.conf) == 1)) || fail "the Include isn't there once"
}
pending() { pacman -Qu | awk '!/ignored/ {print $1}'; }
version() { pacman -Q "$1"; }
END
read -r -d '' tumbleweed <<'END' || true
# Tumbleweed only has a current image, so this makes three packages with an update each.
prepare() {
    zypper -q --non-interactive install rpm-build >/dev/null 2>&1
    for version in 1 2; do for name in try-a try-b try-c; do
        printf '%s\n' "Name: $name" "Version: $version" "Release: 0" "Summary: x" "License: MIT" \
            "BuildArch: noarch" "%description" "x" "%files" >/tmp/x.spec
        rpmbuild -bb --quiet --define "_rpmdir /tmp/$version" /tmp/x.spec >/dev/null 2>&1
    done; done
    rpm -i /tmp/1/noarch/*.rpm
    zypper -q --non-interactive modifyrepo --all --disable >/dev/null 2>&1
    zypper -q --non-interactive addrepo --type plaindir --no-gpgcheck /tmp/2/noarch try >/dev/null 2>&1
    zypper -q --non-interactive refresh >/dev/null 2>&1
}
pending() { zypper -q list-updates -a 2>/dev/null | awk -F' *[|] *' '/^v/ {print $3}'; }
version() { rpm -q "$1"; }
END
leap=$tumbleweed

failed=0
for name in "$@"; do
    [[ -n ${images[$name]:-} ]] || { echo "unknown: $name" >&2; exit 2; }
    script="${!name}
$check"
    podman run --rm --security-opt label=disable -v "$PWD:/repo:ro" "${images[$name]}" \
        bash -c "$script" 2>&1 | sed "s/^/$name: /" || failed=1
done
exit $failed
