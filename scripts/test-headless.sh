#!/usr/bin/env bash
# Run the tests that need a display, in a Weston that shows nothing.
# Usage: test-headless.sh [cargo test arguments, such as -p deskd-ui]
set -euo pipefail

runtime=$(mktemp -d)
weston=
cleanup() {
    [[ -z $weston ]] || kill "$weston" 2>/dev/null || true
    [[ -z $weston ]] || wait "$weston" 2>/dev/null || true
    rm -rf "$runtime"
}
trap cleanup EXIT

# Its own runtime folder keeps the tests away from the running desktop.
export XDG_RUNTIME_DIR=$runtime
unset HYPRLAND_INSTANCE_SIGNATURE DISPLAY
export DBUS_SESSION_BUS_ADDRESS=unix:path=$runtime/no-bus
export WAYLAND_DISPLAY=deskd-test GDK_BACKEND=wayland GSK_RENDERER=cairo
export GSETTINGS_BACKEND=memory GTK_A11Y=none

WAYLAND_DISPLAY='' weston --backend=headless --socket=deskd-test --idle-time=0 \
    --width=1280 --height=800 >"$runtime/weston.log" 2>&1 &
weston=$!
for _ in {1..100}; do
    [[ -S $runtime/deskd-test ]] && break
    sleep 0.05
done
[[ -S $runtime/deskd-test ]] || { cat "$runtime/weston.log" >&2; exit 1; }

(($# > 0)) || set -- --workspace
cargo test "$@" -- --ignored
