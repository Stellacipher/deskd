use std::os::unix::process::ExitStatusExt;
use std::time::Duration;

use deskd_system::MemoryMenu;
use deskd_ui::gdk::Key;

mod common;
use common::{Script, button, desk, rows};

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn typing_finds_any_process() {
    let desk = desk();
    desk.add::<MemoryMenu>();
    let mut needle = Script::start(&desk, "needle", "read line\n");
    let pid = needle.pid();

    desk.open("memory");
    desk.wait("the processes", || rows(&desk) > 1);
    assert!(desk.shows("Type to search"));
    desk.tap(Key::Down);
    // Words in any case. What was selected isn't listed any more, and can't be ended.
    desk.type_text(&format!("{} BASH", needle.name.to_uppercase()));
    assert!(desk.shows(&format!("{} (bash)", needle.name)));
    assert_eq!(rows(&desk), 1);
    assert!(!button(&desk, "End task"));
    desk.idle(Duration::from_millis(2300));
    assert_eq!(rows(&desk), 1, "it stays so with the next reading");
    desk.tap(Key::Down);
    assert!(desk.selected().contains(&pid));
    desk.tap(Key::BackSpace);
    assert!(desk.selected().contains(&pid), "it is still listed");

    // Esc ends the search first.
    desk.tap(Key::Escape);
    assert!(desk.host.current().is_some() && rows(&desk) > 1);
    desk.type_text("nosuchthing");
    assert!(desk.shows("Nothing found") && rows(&desk) == 0);
    desk.tap(Key::Escape);
    assert!(desk.shows("Select a process to end it") && rows(&desk) > 1);

    // By its number, which can be a part of another's, and ended.
    desk.type_text(&pid);
    desk.tap(Key::Down);
    desk.go_to(&needle.name);
    desk.tap(Key::Delete);
    desk.idle(Duration::from_millis(450));
    desk.tap(Key::Delete);
    assert_eq!(needle.process.wait().unwrap().signal(), Some(15));
    let ended = format!("{} (bash) ended", needle.name);
    desk.wait("the end", || desk.shows(&ended));
    desk.idle(Duration::from_millis(2300));
    assert!(desk.shows(&ended));
}
