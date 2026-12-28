//! The ClamAV menu.

use std::cell::{Cell, OnceCell};
use std::env;
use std::rc::{Rc, Weak};

use deskd_core::command::exists;
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::menu::{Card, Context, Menu, NoSettings, Status};
use deskd_ui::rows::Row;

use crate::scan::{last_log, typed_path};

pub struct ClamavMenu {
    context: Context,
    rows: Vec<Row>,
    /// Takes the path to scan. Shown only once asked for.
    path: Row,
    asking: Cell<bool>,
    status: OnceCell<Status>,
    back: Row,
}

impl Menu for ClamavMenu {
    const NAME: &'static str = "clamav";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 420;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let row = |key: &str, text: &str, letter, act: fn(&Self)| {
                let menu = this.clone();
                Row::action(key, text, Some(letter), None, move || {
                    if let Some(menu) = menu.upgrade() {
                        act(&menu);
                    }
                })
            };
            let menu = this.clone();
            Self {
                context: context.clone(),
                rows: vec![
                    row("home", "Scan the home folder", 'h', |menu| {
                        menu.scan(&["home"]);
                    }),
                    row("system", "Scan the whole system", 's', |menu| {
                        menu.scan(&["system"]);
                    }),
                    row("other", "Scan a file or folder…", 'f', |menu| {
                        menu.ask(true)
                    }),
                    row("update", "Update the virus database", 'u', |menu| {
                        menu.start(false, &["clamav-update"]);
                    }),
                    row("log", "Show the last scan", 'l', Self::show_log),
                ],
                path: Row::entry(
                    "path",
                    "Path, such as ~/Downloads",
                    "",
                    false,
                    move |text| {
                        if let Some(menu) = menu.upgrade() {
                            menu.scan_path(text);
                        }
                    },
                ),
                asking: Cell::default(),
                status: OnceCell::new(),
                back: Row::back(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        for row in &self.rows {
            card.add(row);
            if row.key() == "other" {
                card.add(&self.path);
            }
        }
        let _ = self.status.set(card.status());
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = self.rows.clone();
        if self.asking.get() {
            rows.insert(3, self.path.clone());
        }
        rows.push(self.back.clone());
        rows
    }

    fn opened(&self) {
        self.ask(false);
        self.say(hint(exists));
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        let is_cancel = key == Key::Escape && self.asking.get();
        if is_cancel {
            self.ask(false);
            self.context.select("other");
            self.say("");
        }
        is_cancel
    }
}

/// What to say when the menu opens.
fn hint(exists: impl Fn(&str) -> bool) -> &'static str {
    if exists("clamscan") {
        ""
    } else {
        "Install ClamAV to scan"
    }
}

impl ClamavMenu {
    fn say(&self, text: &str) {
        if let Some(status) = self.status.get() {
            status.set(text);
        }
    }

    fn ask(&self, on: bool) {
        self.asking.set(on);
        self.path.widget().set_visible(on);
        self.context.rows_changed();
        if on {
            self.context.select("path");
            self.context.focus_selected();
        }
    }

    /// Close, and have the deskd command do something.
    fn start(&self, in_terminal: bool, job: &[&str]) {
        let deskd = match env::current_exe() {
            Ok(path) => path.with_file_name("deskd"),
            Err(error) => return self.say(&error.to_string()),
        };
        let deskd = deskd.to_string_lossy();
        let words = [&[&*deskd, "run"], job].concat();
        if in_terminal {
            self.context.leave_for_terminal(&words);
        } else {
            self.context.leave_for(&words);
        }
    }

    fn scan(&self, target: &[&str]) {
        let job: Vec<&str> = ["clamav-scan"].iter().chain(target).copied().collect();
        self.start(true, &job);
    }

    fn scan_path(&self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let path = typed_path(&self.context.paths.home, text);
        if path.exists() {
            self.scan(&["path", &path.to_string_lossy()]);
        } else {
            self.say("There is no such file or folder");
        }
    }

    fn show_log(&self) {
        match last_log(&self.context.paths) {
            // Without -R, less shows the control codes of old logs instead of obeying them.
            Some(log) => {
                let log = log.to_string_lossy();
                self.context.leave_for_terminal(&["less", &log]);
            }
            None => self.say("Nothing was scanned yet"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::hint;

    #[test]
    fn a_missing_scanner_is_named() {
        assert_eq!(hint(|program| program == "clamscan"), "");
        assert_eq!(hint(|_| false), "Install ClamAV to scan");
    }
}
