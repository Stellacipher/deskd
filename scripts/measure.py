#!/usr/bin/env python3
"""Compare deskd with the Python popups, in the running Hyprland session.

Usage: measure.py [--no-build]
Menus open and close by themselves for about a minute; leave the keyboard alone.
Uses the installed deskd, and stops deskd.service meanwhile.
"""
import os
import re
import socket
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
DESKD = Path.home() / ".cargo/bin/deskd"
HYPR = f"{os.environ['XDG_RUNTIME_DIR']}/hypr/{os.environ['HYPRLAND_INSTANCE_SIGNATURE']}"
STARTS, OPENINGS = 5, 20


def gdbus(app_id, method, *arguments):
    return ["gdbus", "call", "--session", "--dest", app_id, "--object-path",
            "/" + app_id.replace(".", "/"), "--method", f"org.gtk.Actions.{method}", *arguments]


def pss_mb(pid):
    text = Path(f"/proc/{pid}/smaps_rollup").read_text()
    return int(re.search(r"^Pss:\s+(\d+)", text, re.M)[1]) / 1024


def answers(app_id):
    if app_id != "org.jakestarr.deskd":
        return not subprocess.run(gdbus(app_id, "List"), capture_output=True).returncode
    with socket.socket(socket.AF_UNIX) as deskd:
        return not deskd.connect_ex(f"{os.environ['XDG_RUNTIME_DIR']}/deskd.sock")


def start(command, app_id):
    """Start a daemon. Returns it and the milliseconds until it answers."""
    begin = time.monotonic()
    daemon = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    while not answers(app_id):
        if daemon.poll() is not None or time.monotonic() - begin > 20:
            sys.exit(f"{command[0]} didn't start")
        time.sleep(0.002)
    return daemon, (time.monotonic() - begin) * 1000


def stop(daemon):
    daemon.terminate()
    daemon.wait(10)


def opening(toggle, namespace):
    """Milliseconds from running the command until Hyprland shows the menu."""
    with socket.socket(socket.AF_UNIX) as events:
        events.connect(f"{HYPR}/.socket2.sock")
        events.settimeout(5)
        begin, seen = time.monotonic(), b""
        command = subprocess.Popen(toggle, stdout=subprocess.DEVNULL)
        while f"openlayer>>{namespace}\n".encode() not in seen:
            seen += events.recv(4096)
        took = (time.monotonic() - begin) * 1000
        command.wait()
    time.sleep(0.35)  # let it slide open
    subprocess.run(toggle, stdout=subprocess.DEVNULL, check=True)
    time.sleep(0.15)
    return took


def measure(name, command, app_id, toggle, namespace):
    starts = []
    for _ in range(STARTS):
        daemon, took = start(command, app_id)
        starts.append(took)
        stop(daemon)
    daemon, _ = start(command, app_id)
    try:
        time.sleep(1)
        fresh = pss_mb(daemon.pid)
        opens = [opening(toggle, namespace) for _ in range(OPENINGS)]
        used = pss_mb(daemon.pid)
    finally:
        stop(daemon)
    print(f"{name:22} {fresh:8.1f} {used:8.1f} {statistics.median(starts):9.0f}"
          f" {opens[0]:9.0f} {statistics.median(opens[1:]):9.0f}", flush=True)


def rebuild(*options):
    (HERE.parent / "crates/deskd-pointer/src/menu.rs").touch()
    begin = time.monotonic()
    subprocess.run(["cargo", "build", "--quiet", "-p", "deskd", *options],
                   cwd=HERE.parent, check=True)
    return time.monotonic() - begin


def main():
    active = not subprocess.run(["systemctl", "--user", "--quiet", "is-active", "deskd"]).returncode
    if active:
        subprocess.run(["systemctl", "--user", "stop", "deskd"], check=True)
    try:
        print(f"{'':22} {'MB idle':>8} {'MB used':>8} {'ms start':>9} {'ms first':>9} {'ms open':>9}")
        measure("deskd, 1 menu", [DESKD, "daemon"], "org.jakestarr.deskd",
                [DESKD, "toggle", "pointer"], "deskd")
        for which, name in (("pointer", "Python, 1 menu"), ("all", "Python, every menu")):
            app_id = f"org.jakestarr.measure.{which}"
            measure(name, [HERE / "measure_popups.py", app_id, which], app_id,
                    gdbus(app_id, "Activate", "toggle-pointer", "[]", "{}"), "gtk4-layer-shell")
    finally:
        if active:
            subprocess.run(["systemctl", "--user", "start", "deskd"])
    if "--no-build" not in sys.argv:
        for name, options in (("debug", ()), ("release", ("--release",))):
            subprocess.run(["cargo", "build", "--quiet", "-p", "deskd", *options],
                           cwd=HERE.parent, check=True)
            print(f"rebuild after a menu change, {name}: {rebuild(*options):.1f} s", flush=True)


main()
