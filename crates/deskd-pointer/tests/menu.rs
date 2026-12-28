//! Drives the menu against a stand-in for Hyprland. Run by scripts/test-headless.sh.

use std::cell::RefCell;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_pointer::PointerMenu;
use deskd_ui::menu::Context;
use deskd_ui::{Host, gdk, glib, gtk4 as gtk};
use gtk::prelude::*;

static REFUSE: AtomicBool = AtomicBool::new(false);
static EVALS: AtomicUsize = AtomicUsize::new(0);

struct Test {
    folder: tempfile::TempDir,
    host: Rc<Host>,
    notes: Rc<RefCell<Vec<String>>>,
}

fn hyprland(folder: &tempfile::TempDir) -> Hypr {
    let listener = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buffer = [0; 4096];
            let count = stream.read(&mut buffer).unwrap();
            let reply = match &buffer[..count] {
                b"j/devices" => r#"{"mice":[{"name":"some-pad"},{"name":"usb-mouse"}]}"#,
                b"j/layers" => "{}",
                _ => {
                    EVALS.fetch_add(1, Ordering::SeqCst);
                    if REFUSE.load(Ordering::SeqCst) {
                        "error: no"
                    } else {
                        "ok"
                    }
                }
            };
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    Hypr::at(folder.path().to_owned())
}

impl Test {
    fn new(prepare: impl FnOnce(&Self)) -> Self {
        REFUSE.store(false, Ordering::SeqCst);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().to_owned();
        let paths = Paths {
            config: path.join("deskd"),
            state: path.join("state"),
            user_config: path.clone(),
            root: path.join("root"),
            cache: path.join("cache"),
            home: path.join("home"),
        };
        let notes = Rc::new(RefCell::new(Vec::new()));
        let log = notes.clone();
        let hypr = hyprland(&folder);
        let context = Context::new(
            paths,
            Some(hypr),
            move |_, text| log.borrow_mut().push(text.to_owned()),
            |_| {},
        );
        let test = Self {
            folder,
            host: Host::new(context),
            notes,
        };
        test.write("waybar/colors.css", "@define-color base #000;\n");
        prepare(&test);
        test.host.add::<PointerMenu>();
        test.host.open("pointer");
        EVALS.store(0, Ordering::SeqCst);
        test
    }

    fn with_trackpad(prepare: impl FnOnce(&Self)) -> Self {
        Self::new(|test| {
            test.write("root/sys/class/input/event1/dev", "13:65\n");
            test.write("root/sys/class/input/event1/device/name", "Some Pad\n");
            test.write("root/run/udev/data/c13:65", "E:ID_INPUT_TOUCHPAD=1\n");
            prepare(test);
        })
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.folder.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.folder.path().join(path)).unwrap_or_default()
    }

    fn toml(&self) -> String {
        self.read("deskd/pointer.toml")
    }

    fn state(&self) -> String {
        self.read("state/hypr/pointer.conf")
    }

    fn press(&self, key: gdk::Key) {
        self.host.key(key, gdk::ModifierType::empty());
    }

    fn tap(&self, key: gdk::Key) {
        self.press(key);
        self.host.key_released(key);
    }

    /// The texts on the card that can be seen, top to bottom.
    fn texts(&self) -> Vec<String> {
        fn walk(widget: &gtk::Widget, texts: &mut Vec<String>) {
            if !widget.get_visible() {
                return;
            }
            if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                texts.push(label.text().into());
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                walk(&widget, texts);
                child = widget.next_sibling();
            }
        }
        let mut texts = Vec::new();
        walk(
            &self.host.window("pointer").unwrap().child().unwrap(),
            &mut texts,
        );
        texts
    }

    fn shows(&self, text: &str) -> bool {
        self.texts().iter().any(|shown| shown == text)
    }
}

fn run_for(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        glib::MainContext::default().iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
}

fn trackpad_rows_hide_without_a_trackpad() {
    let test = Test::new(|_| {});
    assert!(
        test.shows("Mouse") && !test.shows("Trackpad"),
        "{:?}",
        test.texts()
    );
    // Up from the first row wraps past Reset, which is disabled, to Back.
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Down);
    test.tap(gdk::Key::Return);
    assert_eq!(test.host.current(), None);

    let test = Test::with_trackpad(|_| {});
    assert!(test.shows("Trackpad") && test.shows("Tap to click"));
}

fn a_change_reaches_toml_and_state_file() {
    let test = Test::with_trackpad(|_| {});
    test.tap(gdk::Key::Right);
    assert!(test.shows("1.1"));
    run_for(250);
    assert_eq!(test.toml(), "[mouse]\nsensitivity = 1.1\n");
    assert!(
        test.state().contains("\nmouse_sensitivity\t1.1\n"),
        "{}",
        test.state()
    );
    assert!(
        test.state().contains("\ntrackpad\tsome-pad\n"),
        "{}",
        test.state()
    );
    // The first trackpad row, then its switches.
    for _ in 0..4 {
        test.tap(gdk::Key::Down);
    }
    test.tap(gdk::Key::Return);
    run_for(250);
    assert!(
        test.toml().ends_with("[trackpad]\nnatural_scroll = true\n"),
        "{}",
        test.toml()
    );
}

fn holding_a_key_saves_the_last_value() {
    let test = Test::new(|_| {});
    for _ in 0..10 {
        test.press(gdk::Key::Right);
        run_for(20);
    }
    run_for(250);
    assert_eq!(test.toml(), "[mouse]\nsensitivity = 2.0\n");
    let evals = EVALS.load(Ordering::SeqCst);
    assert!((1..5).contains(&evals), "{evals} evals");
}

fn closing_right_after_a_change_still_saves() {
    let test = Test::new(|_| {});
    test.tap(gdk::Key::Right);
    test.tap(gdk::Key::Escape);
    assert_eq!(test.toml(), "[mouse]\nsensitivity = 1.1\n");
    run_for(250);
    assert_eq!(EVALS.load(Ordering::SeqCst), 1);
}

fn a_rejected_change_shows_the_old_value() {
    let test = Test::new(|_| {});
    REFUSE.store(true, Ordering::SeqCst);
    test.tap(gdk::Key::Right);
    run_for(250);
    assert!(
        test.shows("Hyprland rejected that setting"),
        "{:?}",
        test.texts()
    );
    assert!(!test.shows("1.1"));
    assert_eq!(test.toml(), "");
    // Nobody would see it on a closed menu.
    test.tap(gdk::Key::Right);
    test.tap(gdk::Key::Escape);
    assert_eq!(test.notes.take(), ["Hyprland rejected that setting"]);
}

fn a_broken_toml_is_explained_in_the_menu() {
    let test = Test::new(|_| {});
    test.write("deskd/pointer.toml", "[mouse]\nscroll = \n");
    test.tap(gdk::Key::Right);
    run_for(250);
    assert!(
        test.texts()
            .iter()
            .any(|text| text.starts_with("pointer.toml, line 2: "))
    );
    assert_eq!(test.toml(), "[mouse]\nscroll = \n");
}

fn a_mistake_at_start_shows_the_last_good_settings() {
    let test = Test::new(|test| {
        test.write("deskd/pointer.toml", "[mouse]\nscroll = \n");
        test.write("state/hypr/pointer.conf", "mouse_scroll\t4.5\n");
    });
    assert!(test.shows("4.5"), "{:?}", test.texts());
    assert_eq!(test.state(), "mouse_scroll\t4.5\n");
}

fn reset_clears_the_toml_and_disables_itself() {
    let test = Test::new(|test| test.write("deskd/pointer.toml", "[mouse]\nscroll = 4.5\n"));
    assert!(test.shows("4.5"));
    test.tap(gdk::Key::r);
    assert!(test.shows("Reset all of these?"));
    test.tap(gdk::Key::y);
    assert_eq!(test.toml(), "[mouse]\n");
    assert!(!test.shows("4.5"));
    // The selection leaves the disabled row.
    test.tap(gdk::Key::Right);
    assert!(test.shows("1.1"));
}

fn editing_the_toml_updates_the_open_menu() {
    let test = Test::new(|_| {});
    test.write("deskd/pointer.toml", "[mouse]\nscroll = 4.5\n");
    test.host.reload_all();
    assert!(test.shows("4.5"));
    assert!(test.state().contains("\nmouse_scroll\t4.5\n"));
    // A refused one is reported, and the old value stays.
    REFUSE.store(true, Ordering::SeqCst);
    test.write("deskd/pointer.toml", "[mouse]\nscroll = 5.5\n");
    test.host.reload_all();
    assert!(test.shows("4.5"));
    assert!(test.state().contains("\nmouse_scroll\t4.5\n"));
    assert_eq!(
        test.notes.take(),
        ["pointer.toml: Hyprland rejected that setting"]
    );
}

fn reloading_during_a_change_keeps_it() {
    let test = Test::new(|_| {});
    test.tap(gdk::Key::Right);
    run_for(250);
    // The menu's own save comes back while the next change waits.
    test.tap(gdk::Key::Right);
    test.host.reload_all();
    assert!(test.shows("1.2"));
    run_for(250);
    assert_eq!(test.toml(), "[mouse]\nsensitivity = 1.2\n");
}

fn unplugged_trackpads_keep_their_speed() {
    let test = Test::with_trackpad(|test| {
        test.write("state/hypr/pointer.conf", "trackpad\tother-pad\n");
    });
    test.tap(gdk::Key::Right);
    run_for(250);
    assert!(
        test.state()
            .ends_with("trackpad\tother-pad\ntrackpad\tsome-pad\n")
    );
}

fn edits_made_while_deskd_was_off_apply() {
    let test = Test::new(|test| test.write("deskd/pointer.toml", "[mouse]\nscroll = 4.5\n"));
    assert!(
        test.state().contains("\nmouse_scroll\t4.5\n"),
        "{}",
        test.state()
    );
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn pointer_menu() {
    gtk::init().unwrap();
    macro_rules! run {
        ($($case:ident),* $(,)?) => {$( eprintln!("  {}", stringify!($case)); $case(); )*};
    }
    run!(
        trackpad_rows_hide_without_a_trackpad,
        a_change_reaches_toml_and_state_file,
        holding_a_key_saves_the_last_value,
        closing_right_after_a_change_still_saves,
        a_rejected_change_shows_the_old_value,
        a_broken_toml_is_explained_in_the_menu,
        a_mistake_at_start_shows_the_last_good_settings,
        reset_clears_the_toml_and_disables_itself,
        editing_the_toml_updates_the_open_menu,
        reloading_during_a_change_keeps_it,
        unplugged_trackpads_keep_their_speed,
        edits_made_while_deskd_was_off_apply,
    );
}
