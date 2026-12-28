#!/usr/bin/env python3
"""Measure the installed deskd in the running Hyprland session.

Usage: measure.py [--build]
  --build  also measure how long rebuilding takes after a change to a menu

Menus open and close by themselves for about a minute; leave the keyboard alone.
deskd.service is stopped meanwhile, and started again at the end.
"""
import argparse
import os
import re
import signal
import socket
import statistics
import subprocess
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DESKD = Path.home() / ".cargo/bin/deskd"
STARTS, OPENINGS = 5, 4


def run(*command, **options):
    return subprocess.run(command, capture_output=True, text=True, **options)


def session():
    """The folders of the user's sockets and of Hyprland's."""
    runtime = os.environ.get("XDG_RUNTIME_DIR")
    instance = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    if not runtime or not instance:
        sys.exit("Run this in a terminal inside Hyprland")
    hypr = Path(runtime, "hypr", instance)
    if not (hypr / ".socket2.sock").exists():
        sys.exit("That Hyprland isn't running any more; open a new terminal")
    return Path(runtime), hypr


def pss_mb(pid):
    text = Path(f"/proc/{pid}/smaps_rollup").read_text()
    return int(re.search(r"^Pss:\s+(\d+)", text, re.M)[1]) / 1024


def start(runtime):
    """Start the daemon. Returns it and the milliseconds until it answers."""
    begin = time.monotonic()
    daemon = subprocess.Popen([DESKD, "daemon"], stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL)
    while True:
        with socket.socket(socket.AF_UNIX) as deskd:
            if not deskd.connect_ex(str(runtime / "deskd.sock")):
                return daemon, (time.monotonic() - begin) * 1000
        if daemon.poll() is not None or time.monotonic() - begin > 20:
            stop(daemon)
            sys.exit(f"deskd didn't start; try: {DESKD} daemon")
        time.sleep(0.002)


def stop(daemon):
    daemon.terminate()
    try:
        daemon.wait(10)
    except subprocess.TimeoutExpired:
        daemon.kill()
        daemon.wait()


def opening(hypr, menu):
    """Milliseconds from running the command until Hyprland shows the menu."""
    with socket.socket(socket.AF_UNIX) as events:
        events.connect(str(hypr / ".socket2.sock"))
        begin, seen = time.monotonic(), b""
        command = subprocess.Popen([DESKD, "open", menu])
        while b"openlayer>>deskd\n" not in seen:
            # Other events come as well, so each wait gets what is left of the time.
            left = begin + 5 - time.monotonic()
            events.settimeout(max(left, 0.001))
            try:
                seen += events.recv(4096)
            except TimeoutError:
                command.wait()
                sys.exit(f"The menu {menu} didn't show within 5 s")
        took = (time.monotonic() - begin) * 1000
        command.wait()
    time.sleep(0.35)  # let it slide open
    run(DESKD, "toggle", menu, check=True)
    time.sleep(0.15)
    return took


def measure(runtime, hypr):
    starts = []
    for _ in range(STARTS):
        daemon, took = start(runtime)
        starts.append(took)
        stop(daemon)
    daemon, _ = start(runtime)
    try:
        time.sleep(1)
        print(f"Start          {statistics.median(starts):6.0f} ms")
        print(f"Memory, fresh  {pss_mb(daemon.pid):6.0f} MB", flush=True)
        # It answers a wrong name with all names.
        menus = run(DESKD, "open", "?").stderr.split("the menus are: ")[1].strip().split(", ")
        print(f"\n{'ms to open':14} {'first':>6} {'later':>6}")
        for menu in menus:
            first, *later = [opening(hypr, menu) for _ in range(OPENINGS)]
            print(f"{menu:14} {first:6.0f} {statistics.median(later):6.0f}", flush=True)
        print(f"\nMemory, used   {pss_mb(daemon.pid):6.0f} MB", flush=True)
    finally:
        stop(daemon)


def measure_builds():
    for name, options in (("debug", ()), ("release", ("--release",))):
        build = ["cargo", "build", "--quiet", "-p", "deskd", *options]
        subprocess.run(build, cwd=REPO, check=True)
        (REPO / "crates/deskd-pointer/src/menu.rs").touch()
        begin = time.monotonic()
        subprocess.run(build, cwd=REPO, check=True)
        print(f"Rebuild, {name}: {time.monotonic() - begin:.1f} s", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--build", action="store_true", help=argparse.SUPPRESS)
    options = parser.parse_args()
    runtime, hypr = session()
    if not DESKD.exists():
        sys.exit("deskd isn't installed; run scripts/install.sh first")
    # So that being stopped also gets to `finally`.
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, lambda *_: sys.exit("Stopped"))
    active = not run("systemctl", "--user", "--quiet", "is-active", "deskd").returncode
    try:
        run("systemctl", "--user", "stop", "deskd")
        measure(runtime, hypr)
    finally:
        if active:
            run("systemctl", "--user", "start", "deskd")
    if options.build:
        measure_builds()


main()
