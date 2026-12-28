//! What earlier updates changed.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fmt, fs};

use anyhow::Result;
use jiff::Timestamp;

use crate::programs::{Programs, Updates};

/// What a notification can show when it is clicked.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    /// The packages that an update of the system changed, by its name in the package
    /// manager's history.
    System(String),
    /// The Flatpak changes in a log, by its file name.
    Flatpak(String),
    /// All of a log.
    Log(String),
}

/// How a list of details starts when it is given as a row to open.
const DETAILS: &str = "details:";

impl fmt::Display for Detail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System(id) => write!(f, "system={id}"),
            Self::Flatpak(log) => write!(f, "flatpak={log}"),
            Self::Log(log) => write!(f, "log={log}"),
        }
    }
}

/// Details as one word.
pub fn encode(details: &[Detail]) -> String {
    let details: Vec<String> = details.iter().map(Detail::to_string).collect();
    format!("{DETAILS}{}", details.join(","))
}

/// None: this isn't about details.
pub fn decode(word: &str) -> Option<Vec<Detail>> {
    let details = word.strip_prefix(DETAILS)?.split(',').filter_map(|detail| {
        let (kind, value) = detail.split_once('=')?;
        match kind {
            // Notifications from before other package managers were supported say dnf.
            "system" | "dnf" => {
                let is_number = value.parse::<u64>().is_ok();
                is_number.then(|| Detail::System(value.to_owned()))
            }
            // Only names of logs, not paths to elsewhere.
            _ if value.contains('/') || value.starts_with('.') => None,
            "flatpak" => Some(Detail::Flatpak(value.to_owned())),
            "log" => Some(Detail::Log(value.to_owned())),
            _ => None,
        }
    });
    Some(details.collect())
}

/// When it happened, if known, and lines to show.
pub type Past = (Option<Timestamp>, Vec<String>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    System,
    Flatpak,
    Log,
}

/// Reads lines such as "Updating app/org.x.App/x86_64/stable".
pub fn flatpak_changes(text: &str) -> Vec<String> {
    let change = |line: &str| {
        let (verb, name) = line.split_once(' ')?;
        let note = match verb {
            "Updating" => "",
            "Installing" => "  (install)",
            _ => return None,
        };
        let [kind, name, _, branch] = name.split('/').collect::<Vec<_>>()[..] else {
            return None;
        };
        let is_ref = ["app", "runtime"].contains(&kind) && !line[verb.len() + 1..].contains(' ');
        is_ref.then(|| format!("{name}  {branch}{note}"))
    };
    text.lines().filter_map(change).collect()
}

impl<P: Programs> Updates<P> {
    /// The logs with the time of their last change, newest first.
    fn all_logs(&self) -> Vec<(SystemTime, PathBuf)> {
        let files = fs::read_dir(&self.logs).into_iter().flatten().flatten();
        let logs = files.filter_map(|file| {
            let is_log = file.path().extension().is_some_and(|end| end == "log");
            is_log.then_some((file.metadata().ok()?.modified().ok()?, file.path()))
        });
        let mut logs: Vec<_> = logs.collect();
        logs.sort_unstable_by(|a, b| b.cmp(a));
        logs
    }

    pub fn last(&self, kind: Kind) -> Past {
        let nothing = |text: &str| (None, vec![text.to_owned()]);
        let time = |time: SystemTime| Timestamp::try_from(time).ok();
        let mut logs = self.all_logs().into_iter();
        match kind {
            Kind::System => {
                let Some((update, start)) = self.last_update(0) else {
                    return nothing("No updates recorded");
                };
                let mut changes = self.changes(&update);
                if changes.is_empty() {
                    changes.push("No package changes recorded".into());
                }
                (Timestamp::from_second(start).ok(), changes)
            }
            Kind::Flatpak => {
                let found = logs.find_map(|(changed, log)| {
                    let changes = flatpak_changes(&read(&log).ok()?);
                    (!changes.is_empty()).then(|| (time(changed), changes))
                });
                found.unwrap_or_else(|| nothing("No updates recorded"))
            }
            // The lists of packages leave out errors, but this has them.
            Kind::Log => {
                let found = logs.find_map(|(changed, log)| {
                    let text = read(&log).ok()?;
                    Some((time(changed), text.lines().map(str::to_owned).collect()))
                });
                found.unwrap_or_else(|| nothing("No logs yet"))
            }
        }
    }

    /// The lines that details stand for.
    pub fn lines(&self, details: &[Detail]) -> Vec<String> {
        let mut lines = Vec::new();
        for detail in details {
            match detail {
                Detail::System(id) => lines.extend(self.changes(id)),
                Detail::Flatpak(log) | Detail::Log(log) => match read(&self.logs.join(log)) {
                    Err(error) => lines.push(format!("{log}: {error}")),
                    Ok(text) if matches!(detail, Detail::Log(_)) => {
                        lines.extend(text.lines().map(str::to_owned));
                    }
                    Ok(text) => lines.extend(flatpak_changes(&text)),
                },
            }
        }
        if lines.is_empty() {
            lines.push("No package changes recorded".into());
        }
        lines
    }
}

/// Programs can print anything into a log.
fn read(log: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(log)?).into_owned())
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::{Duration, UNIX_EPOCH};

    use serde_json::json;

    use super::*;
    use crate::programs::tests::updates;

    #[test]
    fn details_are_one_word() {
        let details = [
            Detail::System("9".into()),
            Detail::Flatpak("a-1.log".into()),
            Detail::Log("b.log".into()),
        ];
        let word = encode(&details);
        assert_eq!(word, "details:system=9,flatpak=a-1.log,log=b.log");
        assert_eq!(decode(&word).unwrap(), details);
        let old = [Detail::System("7".into())];
        assert_eq!(decode("details:dnf=7").unwrap(), old);
        assert_eq!(decode("auto"), None);
        let bad = decode("details:log=../x,log=/etc/passwd,log=..,system=x,nonsense");
        assert_eq!(bad, Some(vec![]));
    }

    #[test]
    fn dnf_changes() {
        let (_folder, updates) = updates();
        let packages = json!([{"packages": [
            {"nevra": "cups-libs-1:2.4-3.fc45.i686", "action": "Upgrade"},
            {"nevra": "cups-libs-1:2.3-1.fc45.i686", "action": "Replaced"},
            {"nevra": "foo-0:1.0-1.fc45.noarch", "action": "Remove"},
        ]}]);
        updates
            .programs
            .say("history info 7", &packages.to_string());
        assert_eq!(
            updates.lines(&[Detail::System("7".into())]),
            [
                "cups-libs.i686  1:2.4-3.fc45",
                "foo.noarch  1.0-1.fc45  (remove)"
            ]
        );
        let nothing = ["No package changes recorded"];
        assert_eq!(updates.lines(&[Detail::System("8".into())]), nothing);
        assert_eq!(updates.lines(&[]), nothing);
    }

    #[test]
    fn changes_in_logs() {
        let (_folder, updates) = updates();
        let text = "Updating appstream data for remote flathub\n\
                    Updating app/o.A/x86_64/stable\nInstalling runtime/o.R/x86_64/45\nend\n";
        fs::write(updates.logs.join("x.log"), text).unwrap();
        let changes = ["o.A  stable", "o.R  45  (install)"];
        assert_eq!(updates.lines(&[Detail::Flatpak("x.log".into())]), changes);
        assert_eq!(updates.lines(&[Detail::Log("x.log".into())]).len(), 4);
        let missing = updates.lines(&[Detail::Log("y.log".into())]);
        assert!(missing[0].starts_with("y.log: "));
    }

    #[test]
    fn the_last_of_each_kind() {
        let (_folder, updates) = updates();
        for (kind, text) in [
            (Kind::System, "No updates recorded"),
            (Kind::Flatpak, "No updates recorded"),
            (Kind::Log, "No logs yet"),
        ] {
            assert_eq!(updates.last(kind), (None, vec![text.to_owned()]));
        }

        let history = json!([
            {"id": 13, "command_line": "dnf install x", "start_time": 900},
            {"id": 12, "command_line": "dnf system-upgrade download", "start_time": 850},
            {"id": 11, "command_line": "/usr/bin/dnf5 automatic --timer", "start_time": 800},
        ]);
        updates.programs.say("history list", &history.to_string());
        let info =
            json!([{"packages": [{"nevra": "foo-0:1.0-1.fc45.noarch", "action": "Upgrade"}]}]);
        updates.programs.say("history info 11", &info.to_string());
        for (name, text, time) in [
            ("update-2.log", "Updating app/o.Old/x/s\n", 100),
            (
                "auto-flatpak-1.log",
                "Updating app/o.New/x/s\nexit status: 0\n",
                200,
            ),
            ("update-3.log", "error: no network\n", 300),
        ] {
            let path = updates.logs.join(name);
            fs::write(&path, text).unwrap();
            let file = File::options().write(true).open(path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(time))
                .unwrap();
        }
        let expect = |kind, time, line: &str| {
            let time = Timestamp::from_second(time).ok();
            assert_eq!(updates.last(kind), (time, vec![line.to_owned()]));
        };
        expect(Kind::System, 800, "foo.noarch  1.0-1.fc45");
        expect(Kind::Flatpak, 200, "o.New  s");
        expect(Kind::Log, 300, "error: no network");
    }
}
