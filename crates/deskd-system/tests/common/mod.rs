//! What the tests of both menus share. Each file is a program of its own, as GTK only works
//! on one thread.
#![allow(dead_code, reason = "no test uses everything")]

use std::process::{Child, Command, Stdio};

use deskd_testing::{Desk, find};
use deskd_ui::gtk4::{self as gtk, prelude::*};

/// A desktop that sees the real processes.
pub fn desk() -> Desk {
    let desk = Desk::new();
    std::os::unix::fs::symlink("/proc", desk.path("root/proc")).unwrap();
    desk
}

/// A script that runs until the test ends, also if that fails.
pub struct Script {
    /// No other process has it, so a search for it finds only this.
    pub name: String,
    pub process: Child,
}

impl Script {
    pub fn start(desk: &Desk, name: &str, text: &str) -> Self {
        let name = format!("{}-{name}.sh", tag());
        desk.write(&name, text);
        let process = Command::new("bash")
            .arg(desk.path(&name))
            .stdin(Stdio::piped()) // for `read` to wait for
            .spawn()
            .unwrap();
        Self { name, process }
    }

    pub fn pid(&self) -> String {
        self.process.id().to_string()
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// What the names of this test's scripts start with.
pub fn tag() -> String {
    format!("deskd{}", std::process::id())
}

/// Whether the button says this and can be pressed.
pub fn button(desk: &Desk, text: &str) -> bool {
    let button = find(&desk.card().unwrap(), &|widget| widget.is::<gtk::Button>());
    let button = button.unwrap().downcast::<gtk::Button>().unwrap();
    button.label().is_some_and(|label| label == text) && button.is_sensitive()
}

/// How many processes are listed.
pub fn rows(desk: &Desk) -> u32 {
    let count = std::cell::Cell::new(0);
    find(&desk.card().unwrap(), &|widget| {
        let is_shown = widget.has_css_class("sys-row") && widget.get_visible();
        count.set(count.get() + u32::from(is_shown));
        false
    });
    count.get()
}
