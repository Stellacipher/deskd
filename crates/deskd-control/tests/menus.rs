use deskd_control::{ControlMenu, SettingsMenu};
use deskd_testing::Desk;
use deskd_ui::gdk::Key;

const CONFIG: &str = ".config/deskd/config.toml";

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn control_panel_and_settings() {
    let desk = Desk::new();
    for name in ["swaync-client", "clamscan", "rofi"] {
        desk.program(name, "");
    }
    desk.add::<ControlMenu>();
    desk.add::<SettingsMenu>();

    // The first menu has no Back.
    desk.open("control");
    assert!(desk.selected().ends_with("Apps"));
    assert!(!desk.shows("Back"));
    desk.enter();
    assert_eq!(desk.host.current(), None);
    assert_eq!(
        desk.compositor.commands(),
        [
            r#"/dispatch hl.dsp.exec_cmd("'rofi' '-show' 'combi' '-combi-modes' 'drun#run' '-modes' 'combi'")"#
        ]
    );

    // Another launcher counts at once.
    desk.write(
        CONFIG,
        "[apps]\nlauncher = [\"my-launcher\", \"--log-level=none\"]\n",
    );
    // It is offered once it is installed.
    desk.open("control");
    assert!(!desk.shows("Apps") && desk.shows("Disk"));
    desk.type_text("launcher");
    assert!(desk.shows("Nothing found"));
    desk.program("my-launcher", "");
    desk.open("control");
    desk.enter();
    assert_eq!(
        desk.compositor.commands(),
        [r#"/dispatch hl.dsp.exec_cmd("'my-launcher' '--log-level=none'")"#]
    );

    std::fs::remove_file(desk.path(CONFIG)).unwrap();

    // Other words find a row too, and a search that finds nothing says so.
    desk.open("control");
    desk.type_text("virus");
    assert!(desk.selected().ends_with("ClamAV"));
    desk.enter();
    assert_eq!(
        desk.notes(),
        ["deskd: There is no menu \"clamav\""],
        "not in this test"
    );
    desk.open("control");
    desk.type_text("xyz");
    assert!(desk.shows("Nothing found"));
    desk.enter();
    desk.tap(Key::Down);
    desk.tap(Key::Escape);
    assert!(!desk.shows("Nothing found"));
    desk.type_text("notif");
    desk.enter();
    assert_eq!(desk.log(), ["swaync-client -t -sw"]);

    // Settings, a menu from it that isn't in this test, and Back.
    desk.open("control");
    desk.type_text("sett");
    desk.enter();
    assert_eq!(desk.host.current(), Some("settings"));
    desk.go_to("Sound");
    desk.enter();
    assert_eq!(desk.notes(), ["deskd: There is no menu \"audio\""]);
    assert!(desk.host.open_at("control/settings", "audio"));
    assert!(desk.selected().ends_with("Sound"));
    desk.go_to("Back");
    desk.enter();
    assert_eq!(desk.host.current(), Some("control"));
    assert!(desk.selected().ends_with("Settings"));

    // The bar over fullscreen windows is a setting.
    desk.open("settings");
    desk.type_text("fullscreen");
    desk.enter();
    let file = ".config/deskd/config.toml";
    assert_eq!(desk.read(file), "[bar]\nover_fullscreen = false\n");
    desk.enter();
    assert_eq!(desk.read(file), "[bar]\nover_fullscreen = true\n");
    desk.write(file, "[bar\n");
    desk.enter();
    assert!(desk.shows("Not saved: config.toml, line 1"));
    assert_eq!(desk.read(file), "[bar\n");
    desk.write(file, "");
    desk.check_sizes();
}
