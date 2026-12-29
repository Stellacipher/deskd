use deskd_testing::Desk;
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::prelude::*;
use deskd_updates::UpdatesMenu;

const DNF: &str = r#"case "$*" in
*check-upgrade*) while [ -e "$HOME/slow" ]; do sleep 0.02; done
    echo '{"upgrades":[{"name":"bash","evr":"5.3-2"},{"name":"vim","evr":"9.2-1"}]}'; exit 100;;
*versionlock*) echo 'Package name: vim';;
*"history list"*) echo '[{"id":7,"command_line":"dnf5 upgrade -y","start_time":1798442546}]';;
*"history info 7"*) echo '[{"packages":[{"nevra":"bash-0:5.3-2.fc45.x86_64","action":"Upgrade"}]}]';;
esac"#;
const FLATPAK: &str = r#"case "$*" in
*remote-ls*--system*) printf 'app/o.New/x/s\tbbb2\tNew App\t2\n';;
esac"#;

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn updates() {
    let desk = Desk::new();
    desk.program("dnf5", DNF);
    desk.program("flatpak", FLATPAK);
    desk.program(
        "systemctl",
        r#"case "$*" in *is-enabled*) while [ -e "$HOME/late" ]; do sleep 0.02; done;; esac
        [ ! -e "$HOME/busy" ] || echo activating; exit 0"#,
    );
    desk.add::<UpdatesMenu>();
    let ready = || desk.wait("the updates", || desk.shows("Install 2 of 3"));

    desk.write("slow", "");
    desk.open("updates");
    assert_eq!(desk.selected(), "✓ Updates Everything  ‹ › U");
    desk.wait("one source", || desk.shows("Checking System…"));
    assert!(desk.shows("New App  2"));
    // Installing now would miss what isn't listed yet.
    desk.tap(Key::i);
    assert_eq!(desk.host.current(), Some("updates"));
    std::fs::remove_file(desk.path("slow")).unwrap();
    ready();
    assert!(
        desk.card().unwrap().height() <= 800 - 29,
        "it fits below the bar"
    );
    assert!(desk.shows("vim  9.2-1") && desk.shows("held") && desk.shows("Unticked packages"));

    // An option only filters.
    desk.log();
    desk.tap(Key::Right);
    assert!(desk.shows("bash  5.3-2") && !desk.shows("New App"));
    assert!(desk.shows("Install 1 of 2"));
    desk.tap(Key::Left);
    ready();
    assert_eq!(desk.log(), Vec::<String>::new(), "it was checked already");
    desk.check_sizes();
    ready();

    // Ticks.
    desk.enter();
    let selected = desk.selected();
    assert!(
        selected.contains("New App") || selected.contains("bash"),
        "{selected}"
    );
    desk.go_to("bash");
    desk.enter();
    assert!(desk.selected().ends_with("will be held"));
    desk.go_to("vim");
    desk.enter();
    assert!(desk.selected().ends_with("System"));
    desk.compositor.commands();
    desk.tap(Key::i);
    assert_eq!(desk.host.current(), None);
    let command = desk.compositor.commands().join("\n");
    let steps = [
        "'hold' 'system' 'bash'",
        "'release' 'system' 'vim'",
        "'install' 'system' 'vim'",
    ];
    for part in [
        "deskd' 'run' 'update-install'",
        "'install' 'flatpak' 'app/o.New/x/s'",
    ]
    .iter()
    .chain(&steps)
    {
        assert!(command.contains(part), "{part} in {command}");
    }

    // Moving to a view shows it. Up from its list leads back to it.
    desk.open("updates");
    ready();
    desk.tap(Key::Down);
    desk.wait("the held ones", || {
        desk.shows("Tick the packages to release")
    });
    assert_eq!(desk.selected(), "✓ Held packages H");
    assert!(desk.shows("Nothing to do"));
    desk.enter();
    desk.enter();
    assert!(desk.shows("Release 1 of 1"));
    desk.tap(Key::Up);
    assert_eq!(desk.selected(), "✓ Held packages H");
    desk.tap(Key::p);
    let text = || {
        let card = desk.card().unwrap();
        let view = deskd_testing::find(&card, &|widget| widget.has_css_class("up-text"));
        use deskd_ui::gtk4::TextView;
        let buffer = view.and_downcast::<TextView>().map(|view| view.buffer());
        buffer.map(|b| b.text(&b.start_iter(), &b.end_iter(), false).to_string())
    };
    desk.wait("the changes", || {
        text().as_deref() == Some("bash.x86_64  5.3-2.fc45")
    });

    // Automatic updates are on.
    desk.go_to("Automatic updates");
    desk.compositor.commands();
    desk.enter();
    let command = desk.compositor.commands().join("\n");
    assert!(command.contains("'update-auto' 'false'"), "{command}");

    // A clicked notification shows its log, which scrolls.
    let lines: Vec<String> = (0..99).map(|line| format!("line {line}")).collect();
    desk.write(".cache/updates/a.log", lines.join("\n"));
    assert!(desk.host.open_at("updates", "details:log=a.log"));
    desk.wait("the log", || {
        text().is_some_and(|text| text.ends_with("line 98"))
    });
    assert!(desk.shows("What changed"));
    desk.wait("a place for it", || {
        desk.card().is_some_and(|card| card.height() > 40)
    });
    desk.idle(std::time::Duration::from_millis(300));
    let mut presses = 0;
    loop {
        desk.tap(Key::Down);
        // The text gets its height bit by bit.
        desk.idle(std::time::Duration::from_millis(10));
        presses += 1;
        if desk.selected().contains("Back") {
            break;
        }
        assert!(presses < 99, "{:?} {:?}", desk.selected(), desk.texts());
    }
    assert!(presses > 5, "{presses}");

    // The distribution's own automatic updates.
    desk.open("updates");
    desk.wait("the others", || {
        desk.shows("dnf5-automatic updates automatically too")
    });
    desk.check_sizes();

    // Another update is running.
    desk.write("busy", "");
    desk.write("late", "");
    desk.open("updates");
    desk.wait("the reason", || desk.shows("An update is running"));
    // It stays when the state of automatic updates is known.
    std::fs::remove_file(desk.path("late")).unwrap();
    desk.idle(std::time::Duration::from_millis(200));
    assert!(desk.shows("An update is running"), "{:?}", desk.texts());
    std::fs::remove_file(desk.path("busy")).unwrap();
    ready();

    // A check that fails.
    desk.program("dnf5", "exit 1");
    desk.open("updates");
    desk.wait("the reason", || desk.shows("Couldn't check System"));
}
