//! Notifications, also about automatic updates.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{Result, bail};
use deskd_core::config::write_atomic;
use deskd_core::paths::Paths;

use crate::packages::Source;
use crate::past::{Detail, encode, flatpak_changes};
use crate::programs::{Programs, Real, Updates, deskd};

/// What system/deskd-updates writes for each source: when it started, what the package
/// manager printed, and its exit status.
const RESULTS: &str = "var/lib/deskd-updates";

/// A notification that shows its details when clicked.
#[derive(Debug, PartialEq)]
pub struct Note {
    pub title: &'static str,
    pub body: String,
    pub details: Vec<Detail>,
    pub is_critical: bool,
}

impl<P: Programs> Updates<P> {
    pub(crate) fn notify(&self, title: &str, body: &str, urgency: &str) {
        let words = ["notify-send", "-a", "updates", "-u", urgency, title, body];
        // There is nobody to tell if this fails too.
        let _ = self.programs.status(&words, None);
    }

    /// Returns whether it is shown.
    pub(crate) fn show(&self, note: &Note) -> Result<bool> {
        let service = "org.freedesktop.Notifications";
        let path = "/org/freedesktop/Notifications";
        let question = [
            "busctl",
            "--user",
            "call",
            service,
            path,
            service,
            "GetServerInformation",
        ];
        if self.text(&question).is_none() {
            return Ok(false);
        }
        let urgency = if note.is_critical {
            "critical"
        } else {
            "normal"
        };
        let (deskd, details) = (deskd()?, encode(&note.details));
        // A unit of its own, as notify-send waits until the notification is closed.
        let words = [
            "systemd-run",
            "--user",
            "--quiet",
            "--collect",
            &deskd,
            "run",
            "update-click",
            urgency,
            note.title,
            &note.body,
            &details,
        ];
        Ok(self.programs.status(&words, None)? == 0)
    }

    /// Tell about a result once each time that its file changes.
    fn report(
        &self,
        kind: &str,
        result: &Path,
        state: &str,
        describe: impl Fn(&str, String) -> Option<Note>,
    ) -> Result<()> {
        let text = match fs::read(result) {
            Ok(text) => String::from_utf8_lossy(&text).into_owned(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => bail!("{}: {error}", result.display()),
        };
        let changed = fs::metadata(result)?.modified()?;
        let stamp = changed.duration_since(UNIX_EPOCH)?.as_secs().to_string();
        let state = self.state.join(state);
        let is_known = fs::read_to_string(&state).is_ok_and(|known| known.trim() == stamp);
        if text.is_empty() || is_known {
            return Ok(());
        }
        // The next run overwrites the result, so the notification gets its own copy.
        let log = format!("auto-{kind}-{stamp}.log");
        if let Some(note) = describe(&text, log.clone()) {
            write_atomic(&self.logs.join(log), &text)?;
            // Not noted as known if it fails, so the next login tries again.
            if !self.show(&note)? {
                return Ok(());
            }
        }
        Ok(write_atomic(&state, &format!("{stamp}\n"))?)
    }

    /// None: nothing changed.
    fn describe(&self, source: Source, text: &str, log: String) -> Option<Note> {
        if !text.trim_end().ends_with("\nexit status: 0") {
            return Some(Note {
                title: match source {
                    Source::System => "Automatic update failed",
                    Source::Flatpak => "Flatpak update failed",
                },
                body: "Click for details".into(),
                details: vec![Detail::Log(log)],
                is_critical: true,
            });
        }
        let (title, count, detail) = match source {
            Source::System => {
                let start = text.lines().next()?.strip_prefix("started: ")?;
                let (update, _) = self.last_update(start.parse().ok()?)?;
                let count = self.changes(&update).len();
                ("System updated", count, Detail::System(update))
            }
            Source::Flatpak => {
                let count = flatpak_changes(text).len();
                ("Flatpaks updated", count, Detail::Flatpak(log))
            }
        };
        (count > 0).then(|| Note {
            title,
            body: format!("{count} updated automatically"),
            details: vec![detail],
            is_critical: false,
        })
    }
}

/// Tell what the last automatic updates did, unless that was told before.
pub fn report_automatic(paths: &Paths) -> Result<()> {
    report_all(&Updates::new(paths))
}

fn report_all<P: Programs>(updates: &Updates<P>) -> Result<()> {
    let mut problems = Vec::new();
    for source in Source::ALL {
        let word = source.word();
        let result = updates.root.join(RESULTS).join(format!("{word}.log"));
        let state = format!("update-notify-{word}.state");
        let told = updates.report(word, &result, &state, |text, log| {
            updates.describe(source, text, log)
        });
        problems.extend(told.err());
    }
    problems.into_iter().next().map_or(Ok(()), Err)
}

/// Show a notification, and its details in the menu if it is clicked.
pub fn show_and_wait(urgency: &str, title: &str, body: &str, details: &str) -> Result<()> {
    wait_for_click(&Real, urgency, title, body, details)
}

fn wait_for_click(
    programs: &impl Programs,
    urgency: &str,
    title: &str,
    body: &str,
    details: &str,
) -> Result<()> {
    let words = [
        "notify-send",
        "-a",
        "updates",
        "-u",
        urgency,
        "-A",
        "default=Show",
        title,
        body,
    ];
    let clicked = programs.output(&words, &[0]).unwrap_or_default();
    if clicked.trim() == "default" {
        programs.status(&[&deskd()?, "open", "updates", details], None)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::programs::tests::{Fake, updates};

    /// Write a result as of then, and return the new notifications.
    fn report(updates: &Updates<Fake>, file: &str, text: &str, time: u64) -> Vec<String> {
        let path = updates.root.join(file);
        write_atomic(&path, text).unwrap();
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(time))
            .unwrap();
        updates.programs.ran.take();
        report_all(updates).unwrap();
        updates.programs.notes()
    }

    const SYSTEM: &str = "var/lib/deskd-updates/system.log";

    fn updated(updates: &Updates<Fake>) {
        let history = json!([
            {"id": 12, "command_line": "dnf install x", "start_time": 900},
            {"id": 11, "command_line": "/usr/bin/dnf5 upgrade -y", "start_time": 800},
        ]);
        updates.programs.say("history list", &history.to_string());
        let package =
            |name| json!({"nevra": format!("{name}-0:1-1.fc45.noarch"), "action": "Upgrade"});
        let info = json!([{"packages": [package("a"), package("b")]}]);
        updates.programs.say("history info 11", &info.to_string());
    }

    #[test]
    fn the_system() {
        let (_folder, updates) = updates();
        updated(&updates);
        let report = |text, time| report(&updates, SYSTEM, text, time);
        let text = "started: 799\nComplete!\nexit status: 0\n";
        let note = "normal System updated 2 updated automatically details:system=11";
        assert_eq!(report(text, 100), [note]);
        assert!(report(text, 100).is_empty(), "told twice");
        // The newest update is from before this.
        assert!(report("started: 801\nNothing to do.\nexit status: 0\n", 150).is_empty());
        let text = "started: 801\nno network\nexit status: 1\n";
        let note =
            "critical Automatic update failed Click for details details:log=auto-system-200.log";
        assert_eq!(report(text, 200), [note]);
        let log = fs::read_to_string(updates.logs.join("auto-system-200.log"));
        assert_eq!(log.unwrap(), text);
    }

    #[test]
    fn flatpak() {
        let (_folder, updates) = updates();
        let file = "var/lib/deskd-updates/flatpak.log";
        let report = |text, time| report(&updates, file, text, time);
        assert!(report("started: 1\nNothing to do.\nexit status: 0\n", 100).is_empty());
        let notes = report("started: 1\nUpdating app/o.A/x/s\nexit status: 0\n", 200);
        assert!(notes[0].starts_with("normal Flatpaks updated 1 updated"));
        let notes = report("started: 1\nerror\nexit status: 1\n", 300);
        assert!(notes[0].starts_with("critical Flatpak update failed"));
    }

    #[test]
    fn tries_again_if_nothing_shows_notifications() {
        let (_folder, updates) = updates();
        updated(&updates);
        let text = "started: 1\nexit status: 0\n";
        let mut outputs = updates.programs.outputs.take();
        let shows = outputs.remove(0); // whether something shows notifications
        updates.programs.outputs.replace(outputs);
        assert!(report(&updates, SYSTEM, text, 100).is_empty());
        updates.programs.outputs.borrow_mut().push(shows);
        assert_eq!(report(&updates, SYSTEM, text, 100).len(), 1);
    }

    #[test]
    fn without_results() {
        let (_folder, updates) = updates();
        report_all(&updates).unwrap();
        assert!(updates.programs.notes().is_empty());
    }

    #[test]
    fn a_click_opens_the_menu() {
        for (answer, count) in [("default\n", 1), ("", 0)] {
            let programs = Fake::default();
            programs.say("notify-send", answer);
            wait_for_click(&programs, "normal", "Title", "Body", "details:dnf=9").unwrap();
            let ran = programs.ran.take();
            assert_eq!(ran.len(), count);
            assert!(
                ran.iter()
                    .all(|line| line.ends_with("deskd open updates details:dnf=9"))
            );
        }
    }
}
