use std::time::Duration;
use std::{env, fs};

use deskd_keybinds::KeybindsMenu;
use deskd_testing::Desk;
use deskd_ui::gdk::{Key, ModifierType};
use serde_json::{Value, json};

const SUPER: ModifierType = ModifierType::SUPER_MASK;
const COPY: &str = ".local/state/deskd/hypr/keybinds.conf";

fn declared(id: &str, name: &str, keys: &str) -> Value {
    json!({"id": id, "name": name, "default": keys, "submap": "",
           "readonly": id.starts_with("mouse"), "protected": name == "Launcher"})
}

fn bind(name: &str, mask: u32, key: &str) -> Value {
    json!({"submap": "", "modmask": mask, "key": key, "description": name})
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn keybinds() {
    let desk = Desk::new();
    let list = env::var("XDG_RUNTIME_DIR").unwrap() + "/hypr-keybinds.json";
    desk.add::<KeybindsMenu>();
    desk.open("keybinds");
    assert!(desk.shows("No keybind list found"));
    let binds = [
        declared("apps.term", "Terminal", "MOD + Return"),
        declared("apps.menu", "Launcher", "MOD + D"),
        declared("mouse.drag", "Drag", "MOD + mouse:272"),
        declared("media.mute", "Mute", "XF86AudioMute"),
    ];
    fs::write(&list, json!(binds).to_string()).unwrap();
    // What Hyprland has after each change.
    let live = |term: Value, more: &[Value]| {
        let mut binds = vec![
            term,
            bind("Launcher", 64, "D"),
            bind("Drag", 64, "mouse:272"),
            bind("Mute", 0, "XF86AudioMute"),
        ];
        binds.extend_from_slice(more);
        desk.compositor.answer("binds", &json!(binds));
    };
    live(bind("Terminal", 64, "Return"), &[]);

    desk.open("keybinds");
    assert_eq!(desk.selected(), "Section All ‹ ›");
    for text in [
        "Mod key",
        "Add a command",
        "Apps: Launcher",
        "Super + Left button",
    ] {
        assert!(desk.shows(text), "{text}");
    }
    desk.check_sizes();

    // Sections and the search.
    desk.tap(Key::Right);
    assert_eq!(desk.selected(), "Section Apps ‹ ›");
    assert!(desk.shows("Terminal") && !desk.shows("Mute") && !desk.shows("Mod key"));
    desk.tap(Key::Left);
    desk.type_text("term");
    assert_eq!(desk.selected(), "Apps: Terminal Super + Return");
    assert!(!desk.shows("Launcher") && !desk.shows("Mod key"));
    desk.type_text("zz");
    assert!(desk.shows("Nothing found"));
    desk.tap(Key::Escape);
    assert!(desk.shows("Mod key") && !desk.shows("Nothing found"));

    // What can't be changed says so.
    desk.go_to("Drag");
    desk.enter();
    assert!(desk.shows("Set in hyprland.lua") && !desk.shows("Change keys"));

    // New keys: only with the mod key, and Hyprland is paused meanwhile.
    desk.go_to("Terminal");
    desk.enter();
    assert!(desk.shows("Default: Super + Return") && !desk.shows("Reset"));
    assert_eq!(desk.selected(), "Change keys");
    desk.compositor.commands();
    desk.enter();
    desk.wait("the question", || {
        desk.shows("Press the new keys for Terminal")
    });
    assert!(desk.compositor.commands()[0].contains("capture()"));
    let none = ModifierType::empty();
    desk.press(Key::Super_L, 0, none);
    desk.press(Key::t, 0, none);
    assert!(desk.shows("That needs Super too"));
    live(bind("Terminal", 65, "T"), &[]);
    desk.press(Key::T, 0, SUPER | ModifierType::SHIFT_MASK);
    assert!(desk.compositor.commands()[0].contains("release()"));
    desk.wait("the end", || desk.shows("Saved"));
    assert_eq!(
        desk.selected(),
        "Apps: Terminal changed   Super + Shift + T"
    );
    let toml = ".config/deskd/keybinds.toml";
    assert_eq!(
        desk.read(toml),
        "[keys]\n\"apps.term\" = \"MOD + SHIFT + T\"\n"
    );
    assert!(
        desk.read(COPY)
            .ends_with("keys\tapps.term\tMOD + SHIFT + T\n")
    );
    desk.host.reload_all();
    desk.idle(Duration::from_millis(50));
    assert_eq!(
        desk.selected(),
        "Apps: Terminal changed   Super + Shift + T"
    );

    // Esc while waiting for keys, and in a question, changes nothing.
    desk.enter();
    desk.enter();
    desk.wait("the question", || desk.shows("Press the new keys"));
    desk.press(Key::Escape, 0, none);
    desk.wait("the end", || !desk.shows("Press the new keys"));
    desk.enter();
    desk.enter();
    desk.wait("the question", || desk.shows("Press the new keys"));
    desk.press(Key::d, 0, SUPER);
    desk.wait("the conflict", || {
        desk.shows("Super + D is used by: Launcher")
    });
    assert_eq!(desk.selected(), "Swap S");
    desk.tap(Key::r);
    desk.wait("the warning", || {
        desk.shows("This changes how you open: Launcher")
    });
    assert_eq!(desk.selected(), "Cancel N");
    desk.tap(Key::Escape);
    assert!(desk.host.current().is_some() && !desk.shows("how you open"));
    desk.compositor.commands();

    // A command.
    desk.go_to("Add a command");
    desk.enter();
    desk.wait("the name", || desk.selected() == "Name");
    desk.fill_in("Notes");
    desk.enter();
    desk.wait("the command", || desk.selected() == "Command");
    desk.fill_in("vi\t~/notes");
    desk.enter();
    desk.wait("the keys", || desk.shows("Press the new keys for Notes"));
    live(bind("Terminal", 65, "T"), &[bind("Notes", 64, "N")]);
    desk.press(Key::n, 0, SUPER);
    desk.wait("the end", || desk.shows("Saved"));
    assert!(desk.read(toml).contains("[custom.1]"));
    assert!(
        desk.read(COPY)
            .contains("custom\tcustom.1\tMOD + N\tNotes\tvi ~/notes\n")
    );
    desk.go_to("Custom: Notes");
    desk.enter();
    assert!(desk.shows("vi ~/notes"));
    desk.go_to("Delete");
    desk.enter();
    assert_eq!(desk.selected(), "Delete this command? Y / N");
    live(bind("Terminal", 65, "T"), &[]);
    desk.tap(Key::y);
    desk.wait("the end", || !desk.shows("Notes") && desk.shows("Saved"));
    assert!(!desk.read(toml).contains("custom"));

    // Hyprland doesn't use it, so the file it reads is put back.
    desk.go_to("Mod key");
    desk.enter();
    desk.go_to("Ctrl + Alt");
    desk.enter();
    desk.wait("the question", || {
        desk.shows("Use Ctrl + Alt for every mod")
    });
    desk.tap(Key::y);
    desk.wait("saving", || desk.shows("Saving…"));
    desk.tap(Key::Escape); // closing doesn't stop it
    assert_eq!(desk.host.current(), None);
    let notes = std::cell::RefCell::new(Vec::new());
    desk.wait("the notification", || {
        notes.borrow_mut().extend(desk.notes());
        !notes.borrow().is_empty()
    });
    assert!(
        notes.borrow()[0].starts_with("Keybinds: Undone: Not applied"),
        "{notes:?}"
    );
    assert!(!desk.read(COPY).contains("mod\t") && !desk.read(toml).contains("mod ="));

    // Hyprland doesn't pause.
    desk.compositor
        .reply("/eval if hl.get_current", "error: not paused");
    desk.open("keybinds");
    desk.go_to("Terminal");
    desk.enter();
    desk.enter();
    desk.wait("the reason", || desk.shows("didn't pause its keybinds"));

    // Changed in the file, with and without a mistake.
    live(bind("Terminal", 64, "X"), &[]);
    desk.write(toml, "[keys]\n\"apps.term\" = \"MOD + X\"\n");
    desk.host.reload_all();
    assert!(desk.shows("Super + X"));
    desk.wait("the copy", || desk.read(COPY).contains("MOD + X"));
    desk.write(toml, "[keys]\n\"apps.term\" = \"X\"\n");
    desk.host.reload_all();
    assert!(desk.notes().join("").contains("keybinds.toml, line 2"));

    // Saved twice in a row. Hyprland never gets the first, which is undone after a while.
    live(bind("Terminal", 64, "B"), &[]);
    desk.write(toml, "[keys]\n\"apps.term\" = \"MOD + A\"\n");
    desk.host.reload_all();
    desk.idle(Duration::from_millis(100));
    desk.write(toml, "[keys]\n\"apps.term\" = \"MOD + B\"\n");
    desk.host.reload_all();
    desk.idle(Duration::from_millis(3000));
    desk.wait("the second", || desk.read(COPY).contains("MOD + B"));
}
