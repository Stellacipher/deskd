//! Notifications, also about automatic updates.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{Result, bail};
use deskd_core::config::write_atomic;
use deskd_core::paths::Paths;

use crate::past::{Detail, encode, flatpak_changes};
use crate::programs::{Programs, Real, Updates, deskd};

/// What dnf5-automatic and system/automatic-updates.conf write.
const DNF_RESULT: &str = "etc/motd.d/dnf5-automatic";
const FLATPAK_RESULT: &str = "var/lib/automatic-updates/flatpak.log";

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
    fn describe_dnf(&self, text: &str, log: String) -> Option<Note> {
        let note = |title, body: String, details| Note {
            title,
            body,
            details: vec![details],
            is_critical: false,
        };
        let log = Detail::Log(log);
        if let Some(error) = dnf_error(text) {
            return Some(Note {
                is_critical: true,
                ..note("Automatic update failed", error, log)
            });
        }
        if text.contains("No new upgrades available") {
            return None;
        }
        let installed = "upgrades have been installed";
        let count = number_before(text, " packages can be upgraded")
            .or_else(|| number_before(text, " new upgrades have been installed"));
        if text.contains("Transaction finished") || text.contains(installed) {
            let transaction = self.last_transaction("dnf5 automatic", 0);
            let body = count.map_or("Updated automatically".into(), |count| {
                format!("{count} updated automatically")
            });
            return Some(note(
                "System updated",
                body,
                transaction.map_or(log, Detail::Dnf),
            ));
        }
        Some(match count {
            Some(count) => {
                let body = format!("{count} packages can be upgraded");
                note("Updates available", body, log)
            }
            None => note("Automatic update", "Click for details".into(), log),
        })
    }
}

/// None: nothing changed.
fn describe_flatpak(text: &str, log: String) -> Option<Note> {
    if !text.trim_end().ends_with("exit status: 0") {
        return Some(Note {
            title: "Flatpak update failed",
            body: "Click for details".into(),
            details: vec![Detail::Log(log)],
            is_critical: true,
        });
    }
    let count = flatpak_changes(text).len();
    (count > 0).then(|| Note {
        title: "Flatpaks updated",
        body: format!("{count} updated automatically"),
        details: vec![Detail::Flatpak(log)],
        is_critical: false,
    })
}

/// The number right before some words.
fn number_before(text: &str, words: &str) -> Option<String> {
    let before = &text[..text.find(words)?];
    let start = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    Some(before[start..].to_owned()).filter(|number| !number.is_empty())
}

/// "Failed to … upgrades" or "Transaction failed".
fn dnf_error(text: &str) -> Option<String> {
    let failed = text.match_indices("Failed to ").find_map(|(at, start)| {
        let rest = &text[at + start.len()..];
        let is_plain = |c: char| c.is_ascii_lowercase() || c == ' ';
        let end = rest.find(|c| !is_plain(c)).unwrap_or(rest.len());
        let end = rest[..end].rfind("upgrades")? + "upgrades".len();
        Some(format!("{start}{}", &rest[..end]))
    });
    let transaction = "Transaction failed";
    failed.or_else(|| text.contains(transaction).then(|| transaction.to_owned()))
}

/// Tell what the last automatic updates did, unless that was told before.
pub fn report_automatic(paths: &Paths) -> Result<()> {
    report_all(&Updates::new(paths))
}

fn report_all<P: Programs>(updates: &Updates<P>) -> Result<()> {
    let dnf = updates.root.join(DNF_RESULT);
    let dnf = updates.report("dnf", &dnf, "update-notify.state", |text, log| {
        updates.describe_dnf(text, log)
    });
    let flatpak = updates.root.join(FLATPAK_RESULT);
    let state = "update-notify-flatpak.state";
    updates.report("flatpak", &flatpak, state, describe_flatpak)?;
    dnf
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

    #[test]
    fn dnf() {
        let (_folder, updates) = updates();
        let history = json!([
            {"id": 12, "command_line": "dnf install x", "start_time": 9},
            {"id": 11, "command_line": "/usr/bin/dnf5 automatic --timer", "start_time": 8},
        ]);
        updates.programs.say("history list", &history.to_string());
        let report = |text, time| report(&updates, DNF_RESULT, text, time);
        let text = "34 packages can be upgraded.\nTransaction finished.\n";
        let note = "normal System updated 34 updated automatically details:dnf=11";
        assert_eq!(report(text, 100), [note]);
        assert!(report(text, 100).is_empty(), "told twice");
        let text = "dnf5-automatic: 23 new upgrades have been installed.\n";
        let note = "normal System updated 23 updated automatically details:dnf=11";
        assert_eq!(report(text, 150), [note]);
        assert!(report("dnf5-automatic: No new upgrades available.\n", 160).is_empty());
        let text = "34 packages can be upgraded.\n";
        let note =
            "normal Updates available 34 packages can be upgraded details:log=auto-dnf-170.log";
        assert_eq!(report(text, 170), [note]);
        let text = "Failed to install upgrades.\n";
        let note = "critical Automatic update failed Failed to install upgrades details:log=auto-dnf-200.log";
        assert_eq!(report(text, 200), [note]);
        let log = fs::read_to_string(updates.logs.join("auto-dnf-200.log"));
        assert_eq!(log.unwrap(), text);
    }

    #[test]
    fn flatpak() {
        let (_folder, updates) = updates();
        let report = |text, time| report(&updates, FLATPAK_RESULT, text, time);
        assert!(report("Nothing to do.\nexit status: 0\n", 100).is_empty());
        let notes = report("Updating app/o.A/x/s\nexit status: 0\n", 200);
        assert!(notes[0].starts_with("normal Flatpaks updated 1 updated"));
        let notes = report("error\nexit status: 1\n", 300);
        assert!(notes[0].starts_with("critical Flatpak update failed"));
    }

    #[test]
    fn tries_again_if_nothing_shows_notifications() {
        let (_folder, updates) = updates();
        let outputs = updates.programs.outputs.take();
        assert!(report(&updates, DNF_RESULT, "Transaction finished.\n", 100).is_empty());
        updates.programs.outputs.replace(outputs);
        assert_eq!(
            report(&updates, DNF_RESULT, "Transaction finished.\n", 100).len(),
            1
        );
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
