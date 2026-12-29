use deskd_testing::Desk;
use deskd_ui::gdk::Key;
use deskd_updates::UpdatesMenu;

/// Systems that update as an image have no packages of their own to update.
#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn only_flatpak() {
    let desk = Desk::new();
    desk.write("root/run/ostree-booted", "");
    desk.program("dnf5", "");
    desk.program(
        "flatpak",
        r#"case "$*" in *remote-ls*--system*) printf 'app/o.New/x/s\tbbb2\tNew App\t2\n';; esac"#,
    );
    desk.program("systemctl", "");
    desk.add::<UpdatesMenu>();
    desk.open("updates");
    // Without a choice of sources, as there is only one.
    assert_eq!(desk.selected(), "✓ Updates U");
    desk.wait("the updates", || desk.shows("Install 1 of 1"));
    desk.tap(Key::Right);
    assert!(desk.shows("New App  2"));
    desk.tap(Key::p);
    desk.wait("the past ones", || desk.shows("Flatpak  ‹ ›"));
    desk.tap(Key::Right);
    assert!(desk.shows("Last log  ‹ ›"));
    desk.check_sizes();
    assert!(!desk.log().iter().any(|line| line.starts_with("dnf5")));
}
