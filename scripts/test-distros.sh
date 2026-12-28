#!/usr/bin/env bash
# Try system/deskd-updates with real package managers, in containers. Needs podman and the
# network.
#
# Usage: test-distros.sh [NAME…], of: fedora debian ubuntu
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."
declare -A images=(
    [fedora]=registry.fedoraproject.org/fedora:44
    # Older images, as current ones may have nothing to update.
    [debian]=docker.io/library/debian:12.5
    [ubuntu]=docker.io/library/ubuntu:24.04
)
(($#)) || set -- "${!images[@]}"

# What runs in the container. It needs functions `pending`, which prints names, and
# `version NAME`.
read -r -d '' check <<'END' || true
set -eu
fail() { echo "FAILED: $*"; exit 1; }
# There is no systemd here.
cat >/usr/bin/systemd-run <<'RUN'
#!/bin/sh
while [ "${1#--}" != "$1" ]; do shift; done
exec "$@"
RUN
chmod +x /usr/bin/systemd-run
updates() { bash /deskd-updates "$@"; }

prepare
mapfile -t names < <(pending)
echo "${#names[@]} updates"
((${#names[@]} >= 2)) || fail "too few updates to try this with"
held=${names[0]} wanted=${names[-1]}
old_held=$(version "$held") old_wanted=$(version "$wanted")
updates hold system "$held" install system "$wanted" >/tmp/log 2>&1 || { tail -20 /tmp/log; fail "install"; }
[[ $(version "$held") == "$old_held" ]] || fail "$held was held, but changed"
[[ $(version "$wanted") != "$old_wanted" ]] || { tail -20 /tmp/log; fail "$wanted wasn't updated"; }
updates release system "$held" >/dev/null
updates install system "$held" >/tmp/log 2>&1 || { tail -20 /tmp/log; fail "install after release"; }
[[ $(version "$held") != "$old_held" ]] || fail "$held was released, but not updated"
code=0; updates install system "$held" remove system "$held" 2>/dev/null || code=$?
((code == 90)) || fail "an odd action gave $code"
echo "held $held, updated $wanted, released $held"
END

read -r -d '' fedora <<'END' || true
# The image is current, so go back to the release's own packages.
prepare() { dnf5 -y --disablerepo=updates distro-sync >/dev/null 2>&1; }
pending() { dnf5 -q check-upgrade --json | grep -o '"name": *"[^"]*"' | cut -d'"' -f4 | sort -u; }
version() { rpm -q "$1"; }
END
read -r -d '' debian <<'END' || true
prepare() { apt-get update -qq; }
pending() { apt-get -s upgrade | awk '/^Inst/ {print $2}'; }
version() { dpkg-query -W "$1"; }
END
ubuntu=$debian

failed=0
for name in "$@"; do
    [[ -n ${images[$name]:-} ]] || { echo "unknown: $name" >&2; exit 2; }
    helper=$(base64 -w0 system/deskd-updates)
    script="base64 -d <<<$helper >/deskd-updates; ${!name}
$check"
    podman run --rm "${images[$name]}" bash -c "$script" 2>&1 | sed "s/^/$name: /" || failed=1
done
exit $failed
