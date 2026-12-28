#!/usr/bin/env python3
"""Run the Python popups under another D-Bus name, for measure.py.

Usage: measure_popups.py APP_ID pointer|all
"""
import re
import sys
from pathlib import Path

HYPRBAR = Path.home() / ".config/waybar/scripts/hyprbar"
sys.dont_write_bytecode = True
sys.path.insert(0, str(HYPRBAR))
from barpopup import PopupHost  # noqa: E402  (restarts this script once, for LD_PRELOAD)

app_id, which = sys.argv[1:]
if which == "pointer":
    from pointer_popup import PointerPopup
    popups = [PointerPopup()]
else:
    # The same list as in hyprbar.py.
    text = (HYPRBAR / "hyprbar.py").read_text()
    names = {}
    exec("\n".join(re.findall(r"^from \w+ import .*Popup.*$", text, re.M)), names)
    popups = eval(re.search(r'PopupHost\("[^"]+", (\[.*?\])\)', text, re.S)[1], names)
raise SystemExit(PopupHost(app_id, popups).run([sys.argv[0], "--prewarm"]))
