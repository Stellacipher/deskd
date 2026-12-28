use deskd_clamav::ClamavMenu;
use deskd_testing::Desk;
use deskd_ui::gdk::Key;

const CONFIG: &str = ".config/deskd/config.toml";

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn clamav() {
    let desk = Desk::new();
    desk.write("My Files/a", "");
    desk.add::<ClamavMenu>();
    let command = || desk.compositor.commands().join("\n");

    desk.open("clamav");
    desk.check_sizes();
    command();
    desk.tap(Key::h);
    let ran = command();
    assert!(
        ran.contains("'alacritty' '-e' '") && ran.contains("/deskd' 'run' 'clamav-scan' 'home'"),
        "{ran}"
    );
    assert_eq!(desk.host.current(), None);
    desk.open("clamav");
    desk.go_to("Update");
    desk.enter();
    let ran = command();
    assert!(
        ran.contains("/deskd' 'run' 'clamav-update'") && !ran.contains("alacritty"),
        "{ran}"
    );

    // A path. Letters are typed then, and Esc only ends that.
    desk.open("clamav");
    assert!(!desk.selected().contains("Path"));
    desk.tap(Key::f);
    assert!(desk.selected().contains("Path"), "{}", desk.selected());
    desk.tap(Key::Escape);
    assert_eq!(desk.host.current(), Some("clamav"));
    assert!(desk.selected().contains("Scan a file or folder"));
    desk.enter();
    desk.fill_in("~/nope");
    desk.enter();
    assert!(desk.shows("There is no such file or folder"));
    desk.fill_in("~/My Files");
    desk.enter();
    let ran = command();
    let path = desk.path("My Files");
    let wanted = format!("'clamav-scan' 'path' '{}'", path.display());
    assert!(ran.contains(&wanted), "{ran}");

    // The newest log.
    desk.open("clamav");
    desk.tap(Key::l);
    assert!(desk.shows("Nothing was scanned yet"));
    for name in ["scan-20260101-1.log", "scan-20261201-1.log", "zzz.txt"] {
        desk.write(&format!(".cache/clamav/{name}"), "");
    }
    desk.write(CONFIG, "[apps]\nterminal = [\"kitty\"]\n");
    desk.tap(Key::l);
    let ran = command();
    assert!(
        ran.contains("'kitty' 'less' '") && ran.contains("scan-20261201-1.log'"),
        "{ran}"
    );
}
