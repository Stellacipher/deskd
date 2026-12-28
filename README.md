# deskd

The menus of a Hyprland desktop as one Rust program. This is a trial with one menu,
Mouse & trackpad. See the [design](docs/superpowers/specs/2026-12-28-deskd-design.md)
and the [results](docs/trial-results.md).

## Install

Building needs `gtk4-devel` and `gtk4-layer-shell-devel`.

```sh
cargo install --path crates/deskd --locked
install -Dm644 systemd/deskd.service ~/.local/share/systemd/user/deskd.service
systemctl --user daemon-reload
deskd import                      # take over hypr/pointer.conf, once
systemctl --user enable --now deskd
deskd toggle pointer
```

`hypr/pointer.lua` has to read `~/.local/state/deskd/hypr/pointer.conf`.
After installing a new build: `systemctl --user restart deskd`.

## Settings

Files in `~/.config/deskd` apply when saved. Every key is optional, and these are the
defaults. `deskd config check` names mistakes.

```toml
# look.toml
[text]
size = 18             # 12 to 22
[menus]
edge = "top"          # the only one for now
row_spacing = 7       # 2 to 16
corners = 12          # 0 to 30
opacity = 95          # 50 to 100
animation = "normal"  # off, fast, normal, slow
```

```toml
# pointer.toml: speeds go from 0.1 to 10
[mouse]
sensitivity = 1.0
scroll = 1.0
[trackpad]
sensitivity = 1.0
scroll = 0.3
natural_scroll = false
tap_to_click = false
```

## Development

| Crate | Holds |
|---|---|
| `deskd` | `deskd`, the command, without GTK so that it is quick; and `deskd-menus`, the daemon, with `registry.rs`, the one list of menus |
| `deskd-core` | Settings files, Hyprland requests, text. No GTK |
| `deskd-ui` | Window, position, rows, keys, styles, live reload |
| `deskd-pointer` | Mouse & trackpad: `settings.rs` without GTK, and `menu.rs` |

- `cargo test --workspace`, and `scripts/test-headless.sh` for the tests that need a
  display (needs `weston`).
- `cargo clippy --workspace --all-targets -- -D warnings`
- `scripts/measure.py` compares with the Python popups.

To add a menu: write a crate with a type that implements `deskd_ui::menu::Menu`, and
name it in `crates/deskd/src/menus/registry.rs`.
