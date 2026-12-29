use std::os::unix::process::ExitStatusExt;
use std::time::Duration;

use deskd_system::MemoryMenu;
use deskd_testing::Desk;
use deskd_ui::gdk::{Key, ModifierType};

mod common;
use common::{Script, button, desk, rows, tag};

/// Select one of the two scripts that are listed. Either can be the first.
fn select(desk: &Desk, script: &Script) {
    for key in [Key::Down, Key::Up] {
        if !desk.selected().contains(&script.name) {
            desk.tap(key);
        }
    }
    assert!(desk.selected().contains(&script.name));
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn ending_a_process() {
    let desk = desk();
    desk.add::<MemoryMenu>();
    let nap = |time| desk.idle(Duration::from_millis(time));
    // One that doesn't end when asked to, once it is ready.
    let stubborn = format!(
        "trap 'echo no' TERM\n: >'{}'\nwhile :; do sleep 0.1; done\n",
        desk.path("ready").display()
    );
    let mut stubborn = Script::start(&desk, "stubborn", &stubborn);
    let mut other = Script::start(&desk, "other", "read line\n");
    desk.wait("the script", || desk.path("ready").exists());

    desk.open("memory");
    desk.wait("the memory", || desk.shows("Cache "));
    assert!(desk.shows("Select a process to end it"));
    assert!(!button(&desk, "End task"));
    desk.type_text(&tag());
    desk.wait("both scripts", || rows(&desk) == 2);
    desk.tap(Key::Down);
    select(&desk, &stubborn);
    assert!(desk.shows(&format!("{} (bash), {}", stubborn.name, stubborn.pid())));

    // It takes two presses, not one that is held.
    assert!(button(&desk, "End task"));
    assert!(desk.host.key(Key::Delete, ModifierType::empty()));
    assert!(button(&desk, "Confirm"));
    nap(450);
    desk.host.key(Key::Delete, ModifierType::empty());
    assert!(button(&desk, "Confirm"));
    desk.host.key_released(Key::Delete);
    // Another selection takes it back.
    select(&desk, &other);
    assert!(button(&desk, "End task"));
    select(&desk, &stubborn);
    assert!(button(&desk, "End task"));
    desk.tap(Key::Delete);
    desk.tap(Key::Delete); // too quick
    assert!(button(&desk, "Confirm"));
    nap(450);
    desk.tap(Key::Delete);
    desk.wait("the offer to force it", || button(&desk, "Force stop"));
    assert!(stubborn.process.try_wait().unwrap().is_none());
    nap(450);
    desk.tap(Key::Delete);
    let status = stubborn.process.wait().unwrap();
    assert_eq!(status.signal(), Some(9));
    let ended = format!("{} (bash) ended", stubborn.name);
    desk.wait("the end", || desk.shows(&ended));
    assert!(!button(&desk, "End task"));

    // One that exits by itself.
    desk.open("memory");
    desk.type_text(&other.name);
    desk.wait("the other script", || rows(&desk) == 1);
    desk.tap(Key::Down);
    assert!(desk.selected().contains(&other.pid()));
    other.process.kill().unwrap();
    other.process.wait().unwrap();
    let exited = format!("{} (bash) has exited", other.name);
    desk.wait("the note", || desk.shows(&exited));
    desk.check_sizes();
}
