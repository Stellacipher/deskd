//! Installs, holds and releases packages. A program of its own does this, so that it
//! goes on without the menu.

use std::fs;

use anyhow::{Context, Result};
use deskd_core::paths::Paths;
use jiff::{Timestamp, ZonedDateTime};
use rustix::fs::{Access, access};

use crate::packages::{Action, Source, Step, TIMER, installation};
use crate::past::{Detail, flatpak_changes};
use crate::programs::{Programs, Updates};
use crate::report::Note;

const NOT_HELD: &str = "Could not save held packages";

/// Do steps, given as an action, a source and a key each.
pub fn install(paths: &Paths, words: &[String]) -> Result<()> {
    let steps = Step::parse_all(words).context("expected ACTION SOURCE KEY …")?;
    let updates = Updates::new(paths);
    updates.run(&steps).inspect_err(|error| {
        // Nobody sees the output of this program.
        updates.notify("Update failed", &format!("{error:#}"), "critical");
    })
}

pub fn set_automatic(paths: &Paths, on: bool) -> Result<()> {
    Updates::new(paths).set_automatic(on)
}

impl<P: Programs> Updates<P> {
    fn set_automatic(&self, on: bool) -> Result<()> {
        if !self.has_helper() {
            return Ok(());
        }
        let action = if on { "enable" } else { "disable" };
        let words = ["pkexec", "systemctl", action, "--now", TIMER];
        if self.programs.status(&words, None)? == 0 {
            self.notify("Updates", &format!("Automatic updates {action}d"), "normal");
        } else {
            let problem = format!("Could not {action} automatic updates");
            self.notify("Updates", &problem, "critical");
        }
        Ok(())
    }

    /// Tells the user if it isn't there.
    fn has_helper(&self) -> bool {
        let is_there = access(&self.helper, Access::EXEC_OK).is_ok();
        if !is_there {
            let helper = self.helper.display();
            let problem = format!("{helper} is missing. Run scripts/install-updates.sh");
            self.notify("Updates", &problem, "critical");
        }
        is_there
    }

    fn run(&self, steps: &[Step]) -> Result<()> {
        let Some(_lock) = self.lock_soon()? else {
            self.notify("Updates", "An update is already running", "normal");
            return Ok(());
        };
        fs::create_dir_all(&self.logs)?;
        let name = ZonedDateTime::now()
            .strftime("update-%Y%m%d-%H%M%S.log")
            .to_string();
        let log = self.logs.join(&name);
        fs::write(&log, "")?;
        let show_log = |title, body: String, is_critical| {
            self.show(&Note {
                title,
                body,
                details: vec![Detail::Log(name.clone())],
                is_critical,
            })
        };

        let is_install = |step: &&Step| step.action == Action::Install;
        let is_installing = steps.iter().any(|step| is_install(&step));
        if is_installing {
            self.notify("Updates", "Installing updates…", "normal");
        }
        // The user's own Flatpaks need no root, and neither do updates of the others.
        let is_own =
            |step: &Step| step.source == Source::Flatpak && installation(&step.key).0 == "--user";
        let (flatpaks, others): (Vec<&Step>, Vec<&Step>) = steps
            .iter()
            .partition(|step| is_install(step) && step.source == Source::Flatpak);
        let (own_holds, as_root): (Vec<&Step>, Vec<&Step>) =
            others.into_iter().partition(|step| is_own(step));
        let (mut failed, mut details) = (Vec::new(), Vec::new());

        if !as_root.is_empty() {
            let helper = self.helper.to_string_lossy();
            if !self.has_helper() {
                return Ok(());
            }
            let since = Timestamp::now().as_second();
            let mut words = vec!["pkexec", &helper];
            words.extend(as_root.iter().flat_map(|step| step.words()));
            match self.programs.status(&words, Some(&log))? {
                0 => {}
                // The question was closed, or the password was wrong.
                126 | 127 => {
                    // Nothing ran, so keep the last real log as the newest.
                    fs::remove_file(&log)?;
                    self.notify("Updates", "Cancelled: not authorized", "normal");
                    return Ok(());
                }
                90 => {
                    let body = "Nothing was installed. Click for the log";
                    show_log(NOT_HELD, body.into(), true)?;
                    return Ok(());
                }
                _ => failed.push(Source::System.name()),
            }
            if as_root.iter().any(is_install) {
                let update = self.last_update(since);
                details.extend(update.map(|(update, _)| Detail::System(update)));
            }
        }

        for step in own_holds {
            let mut words = vec!["flatpak", "mask", "--user"];
            if step.action == Action::Release {
                words.push("--remove");
            }
            words.push(installation(&step.key).1);
            if self.programs.status(&words, Some(&log))? != 0 {
                let body = "No Flatpaks were updated. Click for the log";
                show_log(NOT_HELD, body.into(), true)?;
                return Ok(());
            }
        }

        if !flatpaks.is_empty() {
            let mut is_failed = false;
            for option in ["--system", "--user"] {
                let refs = flatpaks.iter().map(|step| installation(&step.key));
                let refs = refs.filter(|(other, _)| *other == option);
                let refs: Vec<&str> = refs.map(|(_, name)| name).collect();
                if !refs.is_empty() {
                    let words = ["flatpak", "update", option, "-y", "--noninteractive"];
                    let words = [&words[..], &refs].concat();
                    is_failed |= self.programs.status(&words, Some(&log))? != 0;
                }
            }
            if is_failed {
                failed.push(Source::Flatpak.name());
            }
            let text = fs::read(&log)?;
            if !flatpak_changes(&String::from_utf8_lossy(&text)).is_empty() {
                details.push(Detail::Flatpak(name.clone()));
            }
        }

        if !failed.is_empty() {
            let body = format!("{}: click for the log", failed.join(", "));
            show_log("Update failed", body, true)?;
        } else if !is_installing {
            self.notify("Updates", "Held packages saved", "normal");
        } else if details.is_empty() {
            let body = "A held package may be blocking them. Click for the log";
            show_log("No updates installed", body.into(), false)?;
        } else {
            self.show(&Note {
                title: "Updates installed",
                body: "Click to see what changed".into(),
                details,
                is_critical: false,
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::programs::tests::{Fake, updates};

    fn steps(words: &str) -> Vec<Step> {
        let words: Vec<String> = words.split(' ').map(str::to_owned).collect();
        Step::parse_all(&words).unwrap()
    }

    const BOTH: &str = "install system aa install flatpak app/o.N/x/s";

    fn history(updates: &Updates<Fake>, start: i64) {
        let entry = json!([
            {"id": 9, "command_line": "/usr/bin/dnf5 upgrade -y aa", "start_time": start}
        ]);
        updates.programs.say("history list", &entry.to_string());
    }

    /// The last notification after these steps.
    fn end(updates: &Updates<Fake>, words: &str) -> String {
        updates.run(&steps(words)).unwrap();
        updates.programs.notes().pop().unwrap()
    }

    /// What ran, without notifications.
    fn ran(updates: &Updates<Fake>) -> Vec<String> {
        let mut ran = updates.programs.ran.take();
        ran.retain(|line| !line.contains("notify-send") && !line.contains("update-click"));
        ran
    }

    fn count_logs(updates: &Updates<Fake>) -> usize {
        fs::read_dir(&updates.logs).unwrap().count()
    }

    #[test]
    fn installs_both() {
        let (_folder, updates) = updates();
        history(&updates, 9_999_999_999);
        updates
            .programs
            .say("flatpak update", "Updating app/o.N/x86_64/s\n");
        let end = end(&updates, &format!("hold system bb {BOTH}"));
        assert!(
            end.contains("Updates installed") && end.contains("details:system=9,flatpak=update-"),
            "{end}"
        );
        let ran = ran(&updates);
        assert_eq!(ran[0], "pkexec /bin/true hold system bb install system aa");
        assert_eq!(
            ran[1..],
            ["flatpak update --system -y --noninteractive app/o.N/x/s"],
            "the helper gives its log, as not everyone can read the journal"
        );
    }

    /// Root has nothing to do with these.
    #[test]
    fn flatpaks_of_the_user() {
        let (_folder, updates) = updates();
        let words = "hold flatpak user:app/o.A/x/s release flatpak user:app/o.B/x/s \
                     install flatpak user:app/o.B/x/s install flatpak app/o.N/x/s";
        end(&updates, words);
        assert_eq!(
            ran(&updates),
            [
                "flatpak mask --user app/o.A/x/s",
                "flatpak mask --user --remove app/o.B/x/s",
                "flatpak update --system -y --noninteractive app/o.N/x/s",
                "flatpak update --user -y --noninteractive app/o.B/x/s",
            ]
        );
        let end = end(&updates, "hold flatpak user:app/o.A/x/s");
        assert_eq!(end, "normal Updates Held packages saved");
        ran(&updates);

        updates.programs.statuses.replace(vec![("mask", 1)]);
        let end = self::end(&updates, words);
        assert!(end.contains("Could not save held packages"), "{end}");
        assert_eq!(ran(&updates).len(), 1, "nothing is installed");
    }

    #[test]
    fn only_holds() {
        let (_folder, updates) = updates();
        let end = end(&updates, "hold flatpak app/o.N/x/s");
        assert_eq!(end, "normal Updates Held packages saved");
        assert_eq!(updates.programs.notes().len(), 1);
    }

    #[test]
    fn nothing_changed() {
        let (_folder, updates) = updates();
        history(&updates, 5);
        updates
            .programs
            .say("flatpak update", "Nothing to update.\n");
        assert!(end(&updates, BOTH).contains("No updates installed"));
    }

    #[test]
    fn stops_without_permission_or_holds() {
        for (code, title, logs) in [
            (126, "Cancelled: not authorized", 0),
            (127, "Cancelled: not authorized", 0),
            (90, "Could not save held packages", 1),
        ] {
            let (_folder, updates) = updates();
            updates.programs.statuses.replace(vec![("pkexec", code)]);
            assert!(end(&updates, BOTH).contains(title));
            assert_eq!(ran(&updates).len(), 1);
            assert_eq!(count_logs(&updates), logs);
        }
    }

    #[test]
    fn reports_failures() {
        let (_folder, updates) = updates();
        let failing = vec![("pkexec", 1), ("flatpak update", 1)];
        updates.programs.statuses.replace(failing);
        let end = end(&updates, BOTH);
        assert!(end.starts_with("critical Update failed System, Flatpak: click for the log"));
    }

    #[test]
    fn needs_its_helper() {
        let (_folder, mut updates) = updates();
        updates.helper = "/nope".into();
        assert!(end(&updates, "install system aa").contains("scripts/install-updates.sh"));
        assert!(ran(&updates).is_empty());
        updates.set_automatic(true).unwrap();
        let note = updates.programs.notes().pop().unwrap();
        assert!(note.contains("scripts/install-updates.sh") && ran(&updates).is_empty());
    }

    /// It runs as root, so it takes nothing but what `Step` gives it.
    #[test]
    fn the_helper_refuses_odd_words() {
        let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../system/deskd-updates");
        for words in [
            &[][..],
            &["install", "system"],
            &["install", "system", "--setopt=x"],
            &["install", "system", "a;b"],
            &["install", "system", "a-"],
            &["install", "system", "a:"],
            &["install", "flatpak", "app/o.N/x/s"],
            &["hold", "flatpak", "app/o.N"],
            &["remove", "system", "a"],
            &["automatic", "x"],
            &["now"],
            &["now", "-x"],
            &["now", "a", "a;b"],
            &["install", "dnf", "a"],
        ] {
            let status = std::process::Command::new(helper)
                .args(words)
                .stderr(std::process::Stdio::null())
                .status();
            assert_eq!(status.unwrap().code(), Some(90), "{words:?}");
        }
    }

    #[test]
    fn one_update_at_a_time() {
        let (_folder, updates) = updates();
        let _lock = updates.lock().unwrap();
        let end = end(&updates, "install system aa");
        assert_eq!(end, "normal Updates An update is already running");
        assert!(ran(&updates).is_empty());
    }

    #[test]
    fn switches_automatic_updates() {
        let (_folder, updates) = updates();
        updates.set_automatic(true).unwrap();
        let ran = ran(&updates);
        assert_eq!(ran, [format!("pkexec systemctl enable --now {TIMER}")]);
        updates.programs.statuses.replace(vec![("pkexec", 126)]);
        updates.set_automatic(false).unwrap();
        let note = updates.programs.notes().pop().unwrap();
        assert_eq!(note, "critical Updates Could not disable automatic updates");
    }
}
