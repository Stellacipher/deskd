use deskd_disk::DiskMenu;
use deskd_testing::Desk;
use deskd_ui::gdk::Key;

const DF: &str = "cat <<'E'
Type   Size  Used Avail Use% Mounted on
btrfs   60G  8.4G   50G  15% /home
btrfs   60G  8.4G   50G  15% /
ext4   1.8T  1.1T  700G  62% /run/media/me/My Disk
E";

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn disk() {
    let desk = Desk::new();
    desk.program("df", DF);
    // As when a folder can't be read.
    desk.program(
        "du",
        "echo $$ >\"$HOME/du\"; while [ -e \"$HOME/slow\" ]; do sleep 0.02; done
        printf '3.2G\\t/home\\n'; exit 1",
    );
    desk.program("ncdu", "");
    desk.add::<DiskMenu>();

    // The rest doesn't wait for what is measured.
    desk.write("slow", "");
    desk.open("disk");
    desk.wait("the disks", || desk.shows("8.4G of 60G, 15%   50G free"));
    assert!(desk.selected().starts_with("/ "), "{}", desk.selected());
    assert!(desk.shows("measuring…") && desk.shows("1.1T of 1.8T, 62%   700G free"));
    desk.wait("the measuring", || !desk.read("du").trim().is_empty());
    let process = format!("/proc/{}", desk.read("du").trim());
    assert!(std::fs::exists(&process).unwrap());
    desk.tap(Key::Escape);
    desk.wait("its end with the menu", || {
        !std::fs::exists(&process).unwrap()
    });
    std::fs::remove_file(desk.path("slow")).unwrap();
    desk.open("disk");
    desk.wait("the size", || desk.shows("3.2G of 60G, 6%   50G free"));
    assert!(!desk.shows("measuring…"));
    desk.check_sizes();

    desk.wait("the disks", || desk.shows("My Disk"));
    desk.go_to("My Disk");
    desk.compositor.commands();
    desk.enter();
    let command = desk.compositor.commands().join("\n");
    assert!(
        command.contains("'alacritty' '-e' 'ncdu' '-x' '/run/media/me/My Disk'"),
        "{command}"
    );
    assert_eq!(desk.host.current(), None);

    let mine = "[apps]\nterminal = [\"foot\"]\n";
    desk.write(".config/deskd/config.toml", mine);
    desk.open("disk");
    desk.wait("the disks", || desk.shows("My Disk"));
    desk.go_to("My Disk");
    desk.enter();
    let command = desk.compositor.commands().join("\n");
    assert!(command.contains("(\"'foot' 'ncdu'"), "{command}");
}
