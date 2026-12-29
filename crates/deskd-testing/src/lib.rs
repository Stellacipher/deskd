//! Drives menus in tests: a temporary home, stand-in programs and a stand-in Hyprland.
//! These tests need a display and run in scripts/test-headless.sh.

pub mod bus;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_ui::menu::{Context, Menu, Press};
use deskd_ui::{Host, gdk, glib, gtk4 as gtk};
use gtk::prelude::*;

const NONE: gdk::ModifierType = gdk::ModifierType::empty();

/// What the stand-in Hyprland says and was asked.
#[derive(Clone, Default)]
pub struct Compositor {
    answers: Arc<Mutex<HashMap<String, String>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Compositor {
    /// Answer a query, such as "monitors", from now on.
    pub fn answer(&self, query: &str, json: &serde_json::Value) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(format!("j/{query}"), json.to_string());
    }

    /// Say something other than "ok" to requests with this start.
    pub fn reply(&self, start: &str, text: &str) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(start.to_owned(), text.to_owned());
    }

    /// The commands so far, without the queries.
    pub fn commands(&self) -> Vec<String> {
        let mut asked = self.asked.lock().unwrap();
        asked
            .drain(..)
            .filter(|text| text.starts_with('/'))
            .collect()
    }

    /// The queries since the last call to this or `commands`, such as "monitors".
    pub fn queries(&self) -> Vec<String> {
        let mut asked = self.asked.lock().unwrap();
        let asked = asked.drain(..);
        asked
            .filter_map(|text| text.strip_prefix("j/").map(str::to_owned))
            .collect()
    }

    /// Start answering on the socket in this folder.
    pub fn listen(&self, folder: &std::path::Path) -> Hypr {
        let listener = UnixListener::bind(folder.join(".socket.sock")).unwrap();
        let this = self.clone();
        thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buffer = [0; 65536];
                let count = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..count]).into_owned();
                let reply = {
                    let answers = this.answers.lock().unwrap();
                    let found = answers
                        .iter()
                        .find(|(start, _)| request.starts_with(*start));
                    found.map(|(_, reply)| reply.clone())
                };
                let is_query = request.starts_with("j/");
                this.asked.lock().unwrap().push(request);
                let reply = reply.unwrap_or(if is_query { "{}" } else { "ok" }.to_owned());
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        Hypr::at(folder.to_owned())
    }
}

pub struct Desk {
    pub folder: tempfile::TempDir,
    pub paths: Paths,
    pub context: Context,
    pub host: Rc<Host>,
    pub compositor: Compositor,
    notes: Rc<RefCell<Vec<String>>>,
}

impl Desk {
    /// Only one test per program can use GTK, and this must come first in it.
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().to_owned();
        for name in ["bin", ".config/waybar", "root"] {
            fs::create_dir_all(home.join(name)).unwrap();
        }
        // SAFETY: nothing else runs yet that could read the environment.
        unsafe {
            env::set_var("PATH", format!("{}:/usr/bin", home.join("bin").display()));
            env::set_var("HOME", &home);
        }
        gtk::init().unwrap();
        let paths = Paths {
            config: home.join(".config/deskd"),
            state: home.join(".local/state/deskd"),
            cache: home.join(".cache"),
            user_config: home.join(".config"),
            root: home.join("root"),
            home: home.clone(),
        };
        let mut colors = String::new();
        for name in [
            "base",
            "text",
            "subtext",
            "overlay",
            "surface",
            "blue",
            "red",
            "green",
            "yellow",
            "peach",
            "barBorder",
        ] {
            colors += &format!("@define-color {name} #f8f8f2;\n");
        }
        fs::write(home.join(".config/waybar/colors-test.css"), colors).unwrap();
        let link = home.join(".config/waybar/colors.css");
        std::os::unix::fs::symlink("colors-test.css", link).unwrap();
        let compositor = Compositor::default();
        let hypr = compositor.listen(&home);
        let notes = Rc::new(RefCell::new(Vec::new()));
        let noted = notes.clone();
        let context = Context::new(paths.clone(), Some(hypr), move |title, text| {
            noted.borrow_mut().push(format!("{title}: {text}"))
        });
        Self {
            host: Host::new(context.clone()),
            folder,
            paths,
            context,
            compositor,
            notes,
        }
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap_or_default()
    }

    /// A stand-in program that notes its arguments, then runs a script.
    pub fn program(&self, name: &str, script: &str) {
        let (path, log) = (self.path("bin").join(name), self.path("log"));
        let text = format!(
            "#!/bin/sh\necho \"{name} $*\" >>'{}'\n{script}\n",
            log.display()
        );
        // Replaced in one step, as the old one may be running.
        let part = path.with_extension("new");
        fs::write(&part, text).unwrap();
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(part, path).unwrap();
    }

    /// The stand-in programs that ran since the last call.
    pub fn log(&self) -> Vec<String> {
        let text = self.read("log");
        let _ = fs::remove_file(self.path("log"));
        text.lines().map(str::to_owned).collect()
    }

    pub fn notes(&self) -> Vec<String> {
        self.notes.take()
    }

    pub fn add<M: Menu>(&self) {
        self.host.add::<M>();
    }

    /// Let GTK work until something is true. Fails after 5 seconds.
    pub fn wait(&self, what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "waited too long for {what}; the menu shows {:#?}",
                self.texts()
            );
            glib::MainContext::default().iteration(false);
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Let GTK work for a while.
    pub fn idle(&self, time: Duration) {
        let start = Instant::now();
        self.wait("time to pass", || start.elapsed() >= time);
    }

    pub fn open(&self, name: &str) {
        self.host.close();
        assert!(self.host.open(name));
        let card = self.card().unwrap();
        self.wait("the menu to open", || {
            card.is_mapped() && card.height() > 40
        });
    }

    /// The visible part of the open menu.
    pub fn card(&self) -> Option<gtk::Widget> {
        let window = self.host.window(self.host.current()?)?;
        find(window.upcast_ref(), &|widget| widget.has_css_class("card"))
    }

    /// Every text that shows, from top to bottom.
    pub fn texts(&self) -> Vec<String> {
        let mut texts = Vec::new();
        if let Some(card) = self.card() {
            walk(&card, &mut |widget| {
                if widget.is_visible()
                    && let Some(label) = widget.downcast_ref::<gtk::Label>()
                    && !label.text().is_empty()
                {
                    texts.push(label.text().to_string());
                }
            });
        }
        texts
    }

    pub fn shows(&self, text: &str) -> bool {
        self.texts().iter().any(|shown| shown.contains(text))
    }

    /// The texts of the row that is selected, with spaces in between.
    pub fn selected(&self) -> String {
        let card = self.card().expect("a menu is open");
        let mut marked = 0;
        walk(&card, &mut |widget| {
            marked += usize::from(widget.has_css_class("selected"))
        });
        assert_eq!(marked, 1, "rows that look selected");
        let row = find(&card, &|widget| widget.has_css_class("selected"));
        let mut texts = Vec::new();
        walk(&row.expect("a row is selected"), &mut |widget| {
            if let Some(label) = widget.downcast_ref::<gtk::Label>()
                && label.is_visible()
                && !label.text().is_empty()
            {
                texts.push(label.text().to_string());
            }
        });
        texts.join(" ")
    }

    /// Whether the switch in the selected row is on.
    pub fn is_on(&self) -> bool {
        let row = find(&self.card().expect("a menu is open"), &|widget| {
            widget.has_css_class("selected")
        });
        let switch = find(&row.expect("a row is selected"), &|widget| {
            widget.is::<gtk::Switch>()
        });
        let switch = switch.and_downcast::<gtk::Switch>();
        switch.expect("the row has a switch").is_active()
    }

    /// Press Down until a row with this text is selected.
    pub fn go_to(&self, text: &str) {
        let mut seen = Vec::new();
        while !self.selected().contains(text) {
            seen.push(self.selected());
            assert!(seen.len() < 200, "no row {text:?} among {seen:#?}");
            self.tap(gdk::Key::Down);
        }
    }

    /// Press a key and let go. Returns whether the menu used it.
    pub fn tap(&self, key: gdk::Key) -> bool {
        let used = self.host.key(key, NONE);
        self.host.key_released(key);
        used
    }

    /// Press a key with modifiers, as the keyboard does. `code` is its place there.
    pub fn press(&self, key: gdk::Key, code: u32, held: gdk::ModifierType) {
        self.host.press(&Press { key, code, held });
        self.host.key_released(key);
    }

    pub fn enter(&self) {
        self.tap(gdk::Key::Return);
    }

    pub fn type_text(&self, text: &str) {
        for letter in text.chars() {
            let key = gdk::Key::from_name(letter.to_string());
            assert!(self.tap(key.unwrap_or(gdk::Key::space)), "{letter:?}");
        }
    }

    /// Put a text into the entry that is shown.
    pub fn fill_in(&self, text: &str) {
        let card = self.card().unwrap();
        let entry = find(&card, &|widget| {
            widget.is::<gtk::Text>() && widget.is_mapped() && widget.is_visible()
        });
        let entry = entry.expect("an entry shows");
        entry.downcast::<gtk::Text>().unwrap().set_text(text);
    }

    /// Whether every text fits on the card, at every text size.
    pub fn check_sizes(&self) {
        for size in [12, 15, 18, 22] {
            self.write(
                ".config/deskd/look.toml",
                format!("[text]\nsize = {size}\n"),
            );
            self.host.reload_all();
            let name = self.host.current().unwrap();
            self.open(name);
            self.idle(Duration::from_millis(80));
            let card = self.card().unwrap();
            // With the padding, which lists reach into.
            let outer = card.compute_bounds(&card).unwrap();
            walk(&card, &mut |widget| {
                if widget.is::<gtk::Label>() && widget.is_mapped() {
                    let place = widget.compute_bounds(&card).unwrap();
                    let text = widget.downcast_ref::<gtk::Label>().unwrap().text();
                    assert!(
                        place.x() >= outer.x()
                            && place.x() + place.width() <= outer.x() + outer.width() + 0.5,
                        "{text:?} is outside at size {size}: {place:?} of {outer:?}"
                    );
                }
            });
        }
        let _ = fs::remove_file(self.path(".config/deskd/look.toml"));
        self.host.reload_all();
    }
}

impl Default for Desk {
    fn default() -> Self {
        Self::new()
    }
}

fn walk(widget: &gtk::Widget, visit: &mut dyn FnMut(&gtk::Widget)) {
    visit(widget);
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if widget.get_visible() {
            walk(&widget, visit);
        }
        child = widget.next_sibling();
    }
}

/// The first visible widget inside another that fits.
pub fn find(widget: &gtk::Widget, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    let mut found = None;
    walk(widget, &mut |widget| {
        if found.is_none() && wanted(widget) {
            found = Some(widget.clone());
        }
    });
    found
}
