//! The notification bell, red while there are notifications nobody has seen.
//!
//! swaync only tells whether there are any. A file notes whether they were seen:
//! "1" when one arrives, and "0" when the panel opens.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::{env, fs, io, thread};

use anyhow::{Context, Result};
use deskd_core::command;
use deskd_core::field::{Printer, wait_for_write, watch_writes};
use deskd_core::follow::Follow;
use serde_json::{Value, json};

fn unseen_file() -> Result<PathBuf> {
    let folder = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    Ok(PathBuf::from(folder).join("swaync.seen"))
}

fn note_unseen(file: &Path, unseen: bool) -> io::Result<()> {
    fs::write(file, if unseen { "1\n" } else { "0\n" })
}

/// Open or close the notification panel. Its notifications count as seen.
pub fn toggle_panel() -> Result<()> {
    note_unseen(&unseen_file()?, false)?;
    command::run(&["swaync-client", "-t", "-sw"])
}

enum Event {
    Status(String),
    SeenChanged,
    Ended,
}

/// Show the bell. Ends when swaync's client does, and Waybar starts it again.
pub fn run_bell() -> Result<()> {
    let file = unseen_file()?;
    if !file.exists() {
        note_unseen(&file, false)?;
    }
    // The notifications from before this started are nothing new.
    let count = command::output(&["swaync-client", "-c"]).unwrap_or_default();
    let mut bell = Bell::new(count.trim().parse().unwrap_or(0));

    let (sender, events) = mpsc::channel();
    let writes = watch_writes(&file)?;
    let seen = sender.clone();
    thread::spawn(move || {
        while wait_for_write(&writes).is_ok() && seen.send(Event::SeenChanged).is_ok() {}
    });
    let status = Follow::start(&["swaync-client", "-swb"])?;
    thread::spawn(move || {
        for line in status {
            if sender.send(Event::Status(line)).is_err() {
                return;
            }
        }
        let _ = sender.send(Event::Ended);
    });

    let mut printer = Printer::default();
    loop {
        let unseen = fs::read_to_string(&file).is_ok_and(|text| text.trim() == "1");
        printer.print(&bell.shown(unseen))?;
        match events.recv()? {
            Event::Status(line) => {
                if bell.update(&line) {
                    note_unseen(&file, true)?;
                }
            }
            Event::SeenChanged => {}
            Event::Ended => return Ok(()),
        }
    }
}

struct Bell {
    line: String,
    status: Value,
    count: u64,
}

impl Bell {
    fn new(count: u64) -> Self {
        let status =
            json!({"text": count.to_string(), "alt": "none", "tooltip": "", "class": "none"});
        Self {
            line: String::new(),
            status,
            count,
        }
    }

    /// Take a line from swaync. Returns whether a notification arrived.
    fn update(&mut self, line: &str) -> bool {
        let Ok(status) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        let count = status["text"]
            .as_str()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0);
        // A notification can replace an old one, which leaves the count as it was and
        // repeats the line. Apps in a Flatpak sandbox always do this.
        let is_new = count > self.count || (count > 0 && line == self.line);
        self.line = line.to_owned();
        self.status = status;
        self.count = count;
        is_new
    }

    fn shown(&self, unseen: bool) -> Value {
        let mut shown = self.status.clone();
        if (self.count == 0 || !unseen) && shown.is_object() {
            shown["class"] = "none".into();
            shown["alt"] = "none".into();
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(count: u64) -> String {
        json!({"text": count.to_string(), "alt": "notification", "class": "notification",
               "tooltip": format!("{count} notifications")})
        .to_string()
    }

    /// A bell that has shown this many notifications.
    fn bell(count: u64) -> Bell {
        let mut bell = Bell::new(count);
        assert!(!bell.update(&line(count)), "nothing arrived");
        bell
    }

    fn is_red(bell: &Bell, unseen: bool) -> bool {
        bell.shown(unseen)["class"] == "notification"
    }

    #[test]
    fn a_new_notification_shows_red() {
        let mut bell = bell(0);
        assert!(bell.update(&line(1)));
        assert!(is_red(&bell, true));
    }

    #[test]
    fn opening_the_panel_clears_red() {
        assert!(!is_red(&bell(2), false));
        assert_eq!(bell(2).shown(false)["alt"], "none");
        assert_eq!(bell(2).shown(false)["tooltip"], "2 notifications");
    }

    #[test]
    fn no_notifications_show_no_red() {
        assert!(!is_red(&bell(0), true));
    }

    #[test]
    fn red_returns_after_clearing_and_a_new_one() {
        let mut bell = bell(3);
        assert!(!bell.update(&line(0)));
        assert!(bell.update(&line(1)));
    }

    #[test]
    fn dismissing_one_does_not_show_red() {
        assert!(!bell(2).update(&line(1)));
    }

    #[test]
    fn a_replaced_notification_shows_red() {
        assert!(bell(1).update(&line(1)));
    }

    #[test]
    fn a_changed_line_is_not_a_replacement() {
        let open = line(1).replace("\"notification\"", "\"cc-open\"");
        assert!(!bell(1).update(&open));
    }

    #[test]
    fn a_repeated_empty_line_is_not_a_replacement() {
        assert!(!bell(0).update(&line(0)));
    }
}
