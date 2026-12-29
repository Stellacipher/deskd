use std::fs;

use deskd_display::DisplayMenu;
use deskd_testing::Desk;
use deskd_ui::gdk::Key;
use serde_json::{Value, json};

fn monitor(id: u32, name: &str) -> Value {
    json!({
        "id": id, "name": name, "description": format!("Maker {name}"),
        "width": 1920, "height": 1200, "refreshRate": 60.01, "scale": 1, "transform": 0,
        "focused": id == 0, "disabled": false, "mirrorOf": "none",
        "availableModes": ["1920x1200@60.01Hz", "1920x1080@60.01Hz", "1920x1080@144.00Hz"],
        "hardwareDetails": {"vrrCapable": false},
    })
}

/// In place of the process that tries a change, which has tests of its own.
const TRIAL: &str = r#"
for last; do :; done; printf '%s\n' "$last" >"$HOME/trial"
[ ! -e "$HOME/refuse" ] || { printf 'problem\tNo such mode\ndone\t\n'; exit; }
printf 'applied\t\n'; read answer; echo "$answer" >"$HOME/answer"
[ "$answer" != keep ] || cat "$HOME/end"; printf 'done\t\n'"#;

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn displays() {
    let desk = Desk::new();
    desk.program("systemd-run", TRIAL);
    desk.write("end", "saved\t\n");
    desk.write(
        ".config/deskd/display.toml",
        "[\"desc:Maker DP-1\"]\nposition = \"auto-left\"\n",
    );
    let monitors = |all: &[Value]| desk.compositor.answer("monitors all", &json!(all));
    monitors(&[monitor(0, "eDP-1")]);
    desk.add::<DisplayMenu>();
    // What was written while deskd was off gets applied.
    let commands = desk.compositor.commands();
    assert!(commands[0].contains("\"desc:Maker DP-1\"") && commands[0].contains("auto-left"));
    let copy = desk.read(".local/state/deskd/hypr/monitors.conf");
    assert!(copy.contains("desc:Maker DP-1\tpreferred\tauto-left\t1\t0\t0\t\n"));

    // One display: it can't be turned off, and has no rule to reset.
    desk.open("display");
    assert_eq!(desk.selected(), "Resolution 1920 x 1200 ‹ ›");
    assert!(desk.shows("Maker eDP-1"));
    for text in ["Turn off", "Reset", "Position", "Refresh rate", "Keep"] {
        assert!(!desk.shows(text), "{text}");
    }
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "Resolution 1920 x 1080 ‹ ›");
    assert!(desk.shows("Refresh rate") && desk.shows("144.00 Hz"));
    desk.check_sizes();

    // Another gets plugged in, and has a rule.
    monitors(&[monitor(0, "eDP-1"), monitor(1, "DP-1")]);
    desk.wait("the other display", || desk.shows("Turn off"));
    desk.go_to("Display");
    desk.tap(Key::Right);
    assert!(desk.shows("Maker DP-1") && desk.shows("Position") && desk.shows("Reset to defaults"));
    desk.go_to("Position");
    assert_eq!(desk.selected(), "Position Left ‹ ›");

    // Kept.
    desk.go_to("Scale");
    desk.tap(Key::Right);
    desk.tap(Key::a);
    desk.wait("the question", || {
        desk.shows("Keep these settings? Undone in 15 s")
    });
    assert_eq!(desk.selected(), "Undo N");
    let trial: Value = serde_json::from_str(&desk.read("trial")).unwrap();
    assert_eq!(trial["key"], "desc:Maker DP-1");
    assert_eq!(trial["new"]["rule"]["scale"], 1.25);
    assert_eq!(trial["new"]["rule"]["position"], "auto-left");
    assert_eq!(trial["old"]["rule"]["mode"], "1920x1200@60.01");
    assert_eq!(
        (&trial["name"], &trial["then"]),
        (&json!("DP-1"), &json!("Save"))
    );
    let log = desk.log().join("\n");
    assert!(log.starts_with("systemd-run --user --scope"), "{log}");
    desk.wait("a second", || desk.shows("Undone in 14 s"));
    desk.tap(Key::y);
    desk.wait("the end", || desk.shows("Saved"));
    assert_eq!(desk.read("answer"), "keep\n");
    assert!(!desk.shows("Keep these settings"));

    // The answer came too late, or saving failed.
    for (end, text) in [
        ("", "Undone"),
        ("unsaved\tDisk full\n", "Not saved: Disk full"),
    ] {
        desk.write("end", end);
        desk.go_to("Scale");
        desk.tap(Key::Right);
        desk.tap(Key::a);
        desk.wait("the question", || desk.shows("Undone in"));
        desk.tap(Key::y);
        desk.wait("the end", || desk.shows(text) && !desk.shows("Undone in"));
        assert!(!desk.shows("Saved"));
    }

    // Undone, by choice and by closing the menu.
    desk.tap(Key::o);
    desk.wait("the question", || desk.shows("Undone in"));
    let trial: Value = serde_json::from_str(&desk.read("trial")).unwrap();
    assert_eq!(
        (&trial["new"]["off"], &trial["then"]),
        (&json!(true), &json!("LeaveIt"))
    );
    desk.enter();
    desk.wait("the end", || {
        desk.shows("Undone") && !desk.shows("Undone in")
    });
    assert_eq!(desk.read("answer"), "\n");
    assert_eq!(desk.selected(), "Display DP-1 ‹ ›");
    desk.write("answer", "none");
    desk.tap(Key::r);
    desk.wait("the question", || desk.shows("Undone in"));
    desk.tap(Key::Escape);
    assert_eq!(desk.host.current(), None);
    desk.wait("the process", || desk.read("answer") == "\n");

    // Refused.
    desk.write("refuse", "");
    desk.open("display");
    desk.tap(Key::o);
    desk.wait("the reason", || desk.shows("Undone: No such mode"));

    // A rule can also be for a port.
    fs::remove_file(desk.folder.path().join("refuse")).unwrap();
    desk.write(
        ".config/deskd/display.toml",
        "[DP-1]\nposition = \"auto-up\"\n",
    );
    desk.host.reload_all();
    desk.open("display");
    desk.go_to("Display");
    desk.tap(Key::Right);
    assert!(desk.shows("Maker DP-1") && desk.shows("Reset to defaults"));
    desk.go_to("Position");
    assert_eq!(desk.selected(), "Position Above ‹ ›");
    desk.tap(Key::r);
    desk.wait("the question", || desk.shows("Undone in"));
    let trial: Value = serde_json::from_str(&desk.read("trial")).unwrap();
    assert_eq!(trial["key"], "DP-1");
    desk.enter();
    desk.wait("the end", || {
        desk.shows("Undone") && !desk.shows("Undone in")
    });
    let rule = "[\"desc:Maker DP-1\"]\nposition = \"auto-left\"\n";
    desk.write(".config/deskd/display.toml", rule);
    desk.host.reload_all();

    // Changed in the file while it is open.
    desk.compositor.commands();
    desk.write(".config/deskd/display.toml", "[DP-9]\nscale = 2.0\n");
    desk.host.reload_all();
    let commands = desk.compositor.commands().join("\n");
    assert!(commands.contains("output = \"DP-9\"") && commands.contains("scale = 2,"));
    assert!(commands.contains("\"desc:Maker DP-1\", mode = \"preferred\", position = \"auto\""));
    desk.write(".config/deskd/display.toml", "[DP-9]\nscale = \"big\"\n");
    desk.host.reload_all();
    assert_eq!(desk.compositor.commands(), Vec::<String>::new());
    assert!(desk.notes().join("").contains("display.toml, line 2"));

    monitors(&[]);
    desk.open("display");
    assert!(desk.shows("Hyprland did not list any displays"));
    assert_eq!(desk.selected(), "← Back");
}
