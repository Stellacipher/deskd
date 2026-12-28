use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use deskd_system::{CpuMenu, MemoryMenu};
use deskd_testing::{Desk, find};
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::{self as gtk, prelude::*};

/// Ends with the test, also if that fails.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Uses so much memory that it is listed first.
const HOG: &str = "import signal, time\n\
    signal.signal(signal.SIGTERM, lambda *_: print('no'))\n\
    data = b'x' * 700_000_000\n\
    while True: time.sleep(1)\n";

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn system() {
    let desk = Desk::new();
    std::os::unix::fs::symlink("/proc", desk.path("root/proc")).unwrap();
    desk.write("root/sys/class/hwmon/hwmon3/name", "k10temp\n");
    desk.write("root/sys/class/hwmon/hwmon3/temp1_input", "61500\n");
    desk.write("hog.py", HOG);
    desk.add::<MemoryMenu>();
    desk.add::<CpuMenu>();
    let button = |text: &str| {
        let button = find(&desk.card().unwrap(), &|widget| widget.is::<gtk::Button>());
        let button = button.unwrap().downcast::<gtk::Button>().unwrap();
        button.label().is_some_and(|label| label == text) && button.is_sensitive()
    };
    let nap = |time| desk.idle(Duration::from_millis(time));

    // Its total and temperature come with the second reading.
    desk.open("cpu");
    assert!(desk.shows("…"));
    desk.wait("the CPU's use", || {
        desk.shows("61°C   ") && desk.shows("0.0%")
    });
    desk.check_sizes();

    let mut hog = Started(
        Command::new("python3")
            .arg(desk.path("hog.py"))
            .spawn()
            .unwrap(),
    );
    let pid = hog.0.id().to_string();
    desk.open("memory");
    assert!(desk.shows("Cache ") && desk.shows("Select a process to end it"));
    assert!(!button("End task"));
    desk.wait("the program to be the first", || {
        desk.tap(Key::Escape);
        desk.open("memory");
        desk.tap(Key::Down);
        desk.selected().contains(&pid)
    });
    assert!(desk.selected().starts_with("hog.py (python3)"));
    assert!(desk.shows(&format!("hog.py (python3), {pid}")));

    // It takes two presses, not one that is held.
    assert!(button("End task"));
    assert!(desk.host.key(Key::Delete, gtk::gdk::ModifierType::empty()));
    assert!(button("Confirm"));
    nap(450);
    desk.host.key(Key::Delete, gtk::gdk::ModifierType::empty());
    assert!(button("Confirm"));
    desk.host.key_released(Key::Delete);
    // Another selection takes it back.
    desk.tap(Key::Down);
    assert!(!button("Confirm") && !desk.selected().contains(&pid));
    desk.tap(Key::Up);
    assert!(button("End task"));
    desk.tap(Key::Delete);
    desk.tap(Key::Delete); // too quick
    assert!(button("Confirm"));
    nap(450);
    desk.tap(Key::Delete);
    desk.wait("the offer to force it", || button("Force stop"));
    assert!(hog.0.try_wait().unwrap().is_none());
    nap(450);
    desk.tap(Key::Delete);
    let status = hog.0.wait().unwrap();
    assert_eq!(status.signal(), Some(9));
    desk.wait("the end", || desk.shows("hog.py (python3) ended"));
    assert!(!button("End task"));

    // One that exits by itself.
    let mut hog = Started(
        Command::new("python3")
            .arg(desk.path("hog.py"))
            .spawn()
            .unwrap(),
    );
    let pid = hog.0.id().to_string();
    desk.wait("the program to be the first", || {
        desk.open("memory");
        desk.tap(Key::Down);
        desk.selected().contains(&pid)
    });
    hog.0.kill().unwrap();
    hog.0.wait().unwrap();
    desk.wait("the note", || desk.shows("hog.py (python3) has exited"));
    desk.check_sizes();

    // Typing finds any process, also one that uses too little to be listed.
    desk.write("needle.sh", "read line\n");
    let mut needle = Started(
        Command::new("bash")
            .arg(desk.path("needle.sh"))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let pid = needle.0.id().to_string();
    let rows = || {
        let count = std::cell::Cell::new(0);
        find(&desk.card().unwrap(), &|widget| {
            let is_shown = widget.has_css_class("sys-row") && widget.get_visible();
            count.set(count.get() + u32::from(is_shown));
            false
        });
        count.get()
    };
    desk.open("memory");
    assert!(desk.shows("Type to search") && !desk.shows("needle.sh (bash)"));
    let all = rows();
    assert!(all > 1);
    desk.tap(Key::Down);
    let other = desk.selected();
    desk.type_text("Needle BASH");
    assert!(desk.shows("needle.sh (bash)"));
    assert_eq!(rows(), 1);
    // What isn't listed any more can't be ended.
    assert!(!desk.shows(&other) && !button("End task"));
    desk.idle(Duration::from_millis(2300));
    assert_eq!(rows(), 1, "it stays so with the next reading");
    desk.tap(Key::Down);
    assert!(desk.selected().contains(&pid));
    desk.tap(Key::BackSpace);
    assert!(desk.selected().contains(&pid), "it is still listed");

    // Esc ends the search first.
    desk.tap(Key::Escape);
    assert!(desk.host.current().is_some() && rows() >= all.min(60));
    desk.type_text("nosuchthing");
    assert!(desk.shows("Nothing found") && rows() == 0);
    desk.tap(Key::Escape);
    assert!(desk.shows("Select a process to end it") && rows() > 1);

    // By its number, and ended.
    desk.type_text(&pid);
    desk.tap(Key::Down);
    while !desk.selected().starts_with("needle.sh") {
        desk.tap(Key::Down); // the number can be a part of another's
    }
    desk.tap(Key::Delete);
    nap(450);
    desk.tap(Key::Delete);
    assert_eq!(needle.0.wait().unwrap().signal(), Some(15));
    desk.wait("the end", || desk.shows("needle.sh (bash) ended"));
    desk.idle(Duration::from_millis(2300));
    assert!(desk.shows("needle.sh (bash) ended"));

    // The next opening starts without a search.
    desk.open("cpu");
    desk.wait("the processes", || rows() > 1);
    desk.type_text("nosuchthing");
    assert!(desk.shows("Nothing found"));
    desk.check_sizes();
    desk.open("cpu");
    assert!(desk.shows("Type to search"));
    desk.wait("the processes", || rows() > 1);
}
