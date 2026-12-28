# Trial results

Measured on 2026-12-28 in the Claude VM (Hyprland 0.57.2, GTK 4.24, no 3D
acceleration) with `scripts/measure.py`. Memory is PSS. "Used" is after opening the
menu 20 times. Times are medians: 5 starts, 19 openings after the first.

| | MB idle | MB used | ms start | ms first opening | ms opening |
|---|---|---|---|---|---|
| deskd, 1 menu | 44 | 101 | 251 | 412 | 121 |
| Python, 1 menu | 60 | 117 | 451 | 355 | 89 |
| Python, every menu | 69 | 125 | 979 | 398 | 86 |
| **With GTK's Cairo renderer** | | | | | |
| deskd, 1 menu | 14 | 18 | 108 | 138 | 118 |
| Python, 1 menu | 29 | 34 | 305 | 105 | 88 |
| Python, every menu | 38 | 42 | 694 | 119 | 90 |

Rebuilding after a change to a menu: 0.8 s (debug), 2.3 s (release). A first release
build takes about a minute.

## What this shows

- **Rust saves about 16 MB and starts about twice as fast.** More menus will add to
  deskd's numbers; the whole Python app is about 9 MB above its single menu.
- **The renderer matters far more than the language.** GTK's default renderer costs
  55 to 85 MB in either version. This VM draws with the CPU, so the real machine will differ.
- **Opening is about 30 ms slower than Python, and this is fixable.** The `deskd`
  command loads all of GTK (45 ms) only to send one message; `gdbus`, which the bar
  uses today, takes 7 ms. Sent with `gdbus`, deskd opened in 76 ms, faster than Python.
  The same would happen to every `deskd bar ...` field, so it should be solved before
  phase 5: a small `deskd` without GTK, and a second program that shows the menus.
- **Rebuilding is not a burden** at this size.
- `LD_PRELOAD` is no longer needed.

## To try on the real machine

- `scripts/measure.py`, then `GSK_RENDERER=cairo scripts/measure.py`.
- How the menu feels, with mouse clicks and held keys, and how the slide looks with Cairo.
- Whether the trackpad is found: its four rows should show, and changes should apply.
- Logging in: `systemctl --user status deskd` should be active without help.
- Editing `~/.config/deskd/pointer.toml` by hand, also with a mistake in it.
