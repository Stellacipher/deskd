//! zypper. Holds are package locks. Tumbleweed doesn't support updating only some packages,
//! so there it updates all but the locked.

use std::fs;
use std::time::SystemTime;

use super::{Entry, files, seconds, touched};
use crate::packages::{Held, Pending, Waiting};
use crate::programs::{Programs, Updates};

pub fn held<P: Programs>(updates: &Updates<P>) -> Held {
    let text = updates.text(&["zypper", "--xmlout", "locks"]);
    let text = text.unwrap_or_default();
    let locks = text.split("<lock ").skip(1).filter_map(|lock| {
        let value = |tag: &str| {
            let (_, rest) = lock.split_once(&format!("<{tag}>"))?;
            Some(rest.split_once('<')?.0)
        };
        let name = value("name")?;
        let is_package = value("type").is_none_or(|kind| kind == "package");
        // The helper only takes names of packages.
        is_package.then(|| (name.to_owned(), !name.contains(['*', '?', '['])))
    });
    locks.collect()
}

pub fn pending<P: Programs>(updates: &Updates<P>) -> Option<Pending> {
    // Without lists it would find no updates.
    if !has_lists(updates) {
        return None;
    }
    // Without -a it leaves out locked packages.
    let words = ["zypper", "-q", "--non-interactive", "list-updates", "-a"];
    let text = updates.text(&words)?;
    // As in: vl | Main Repository | curl | 8.6.0-2.2 | 8.14.1-4.1 | x86_64
    let upgrades = text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        let [status, _, name, _, version, _] = fields[..] else {
            return None;
        };
        let waiting = Waiting {
            label: format!("{name}  {version}"),
            held: status.ends_with('l'),
        };
        status.starts_with('v').then(|| (name.to_owned(), waiting))
    });
    Some(upgrades.collect())
}

const LISTS: &str = "var/cache/zypp/raw";

pub fn has_lists<P: Programs>(updates: &Updates<P>) -> bool {
    files(&updates.root.join(LISTS)).next().is_some()
}

/// The newest, as those of repositories that are switched off stay.
pub fn refreshed<P: Programs>(updates: &Updates<P>) -> Option<SystemTime> {
    let repositories = files(&updates.root.join(LISTS));
    let lists = repositories.map(|folder| folder.join("repodata/repomd.xml"));
    lists.filter_map(|file| touched(&file)).max()
}

/// Only root can read zypper's own, so system/deskd-updates keeps what its updates add.
pub fn history<P: Programs>(updates: &Updates<P>) -> Vec<Entry> {
    let places = [
        "var/log/zypp/history",
        "var/lib/deskd-updates/zypper-history",
    ];
    let mut texts = places
        .iter()
        .map(|place| fs::read(updates.root.join(place)));
    let text = texts.find_map(Result::ok).unwrap_or_default();
    let mut entries: Vec<Entry> = Vec::new();
    for line in String::from_utf8_lossy(&text).lines() {
        let fields: Vec<&str> = line.split('|').collect();
        match fields[..] {
            [time, "command", _, command, ..] => {
                entries.extend(seconds(time).map(|start| Entry {
                    start,
                    is_update: is_update(command),
                    lines: Vec::new(),
                }));
            }
            // It doesn't tell new packages from new versions.
            [_, action @ ("install" | "remove "), name, version, arch, ..] => {
                let note = if action == "install" {
                    ""
                } else {
                    "  (remove)"
                };
                if let Some(entry) = entries.last_mut() {
                    entry.lines.push(format!("{name}.{arch}  {version}{note}"));
                }
            }
            _ => {}
        }
    }
    entries
}

/// Whether a command, with each word in quotes, updates packages.
fn is_update(command: &str) -> bool {
    let words = command.split(' ').map(|word| word.trim_matches('\''));
    // The first word that isn't an option says what to do.
    let action = words.skip(1).find(|word| !word.starts_with('-'));
    action.is_some_and(|action| ["update", "up", "dist-upgrade", "dup", "patch"].contains(&action))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::manager::Manager;
    use crate::packages::Source;
    use crate::programs::tests::{Fake, updates};

    macro_rules! saved {
        ($name:literal) => {
            include_str!(concat!("../../tests/data/zypper/", $name))
        };
    }

    fn zypper(pending: &str, locks: &str) -> (tempfile::TempDir, Updates<Fake>) {
        let (folder, mut updates) = updates();
        updates.manager = Some(Manager::Zypper);
        updates.programs.say("list-updates -a", pending);
        updates.programs.say("locks", locks);
        fs::create_dir_all(updates.root.join("var/cache/zypp/raw/repo-oss")).unwrap();
        (folder, updates)
    }

    #[test]
    fn lists_locked_packages_too() {
        let (_folder, updates) = zypper(saved!("pending.txt"), saved!("locks.xml"));
        let packages = updates.available(Source::System).unwrap();
        let shown: Vec<_> = packages
            .iter()
            .map(|p| (p.label.as_str(), p.held, p.fixed))
            .collect();
        assert_eq!(
            shown,
            [
                ("curl  8.14.1-150600.4.40.1", true, false),
                ("libcurl4  8.14.1-150600.4.40.1", false, false)
            ]
        );
        assert_eq!(updates.all_held()[0].key, "curl");
    }

    #[test]
    fn locks_of_other_kinds() {
        // A pattern can't be released from here, and a lock on a patch is no package.
        let locks = "<locks size=\"2\"><lock number=\"1\"><name>cur*</name><type>package</type>\
                     </lock>\n<lock number=\"2\"><name>fix-1</name><type>patch</type></lock>\
                     <lock number=\"3\"><name>any</name></lock></locks>";
        let (_folder, updates) = zypper(saved!("pending.txt"), locks);
        assert!(updates.available(Source::System).unwrap()[0].fixed);
        let held: Vec<_> = updates
            .all_held()
            .into_iter()
            .map(|p| (p.key, p.fixed))
            .collect();
        assert_eq!(held, [("any".to_owned(), false), ("cur*".to_owned(), true)]);
    }

    #[test]
    fn tells_no_updates_from_a_failed_check() {
        let (_folder, updates) = zypper("No updates found.\n", "");
        assert_eq!(updates.available(Source::System), Some(vec![]));
        updates.programs.outputs.take();
        assert_eq!(updates.available(Source::System), None);
    }

    #[test]
    fn the_history_has_the_last_update() {
        let (_folder, updates) = zypper("", "");
        let folder = updates.root.join("var/log/zypp");
        fs::create_dir_all(&folder).unwrap();
        let later = "2026-12-28 23:00:00|command|root@host|'zypper' 'install' 'update-tool'|\n\
                     2026-12-28 23:00:01|install|update-tool|1-1|noarch||repo|0|\n";
        fs::write(
            folder.join("history"),
            format!("# note\n{}{later}", saved!("history")),
        )
        .unwrap();
        let (update, start) = updates.last_update(0).unwrap();
        assert_eq!(start, seconds("2026-12-28 22:42:19").unwrap());
        let new = [
            "libcurl4.x86_64  8.14.1-150600.4.40.1",
            "curl.x86_64  8.14.1-150600.4.40.1",
        ];
        assert_eq!(updates.changes(&update), new);
    }

    #[test]
    fn reads_what_the_helper_kept_of_the_history() {
        // Only root can read zypper's own.
        let (_folder, updates) = zypper("", "");
        let folder = updates.root.join("var/lib/deskd-updates");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("zypper-history"), saved!("history")).unwrap();
        let (update, _) = updates.last_update(0).unwrap();
        assert_eq!(updates.changes(&update).len(), 2);
    }

    #[test]
    fn says_when_the_lists_are_old_or_missing() {
        let (_folder, updates) = zypper("No updates found.\n", "");
        let raw = updates.root.join("var/cache/zypp/raw");
        fs::remove_dir_all(&raw).unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        // zypper would say that there are no updates.
        assert_eq!(updates.available(Source::System), None);
        let hint = updates.hint(SystemTime::now()).unwrap();
        assert_eq!(hint, "Package lists are missing: sudo zypper refresh");

        fs::create_dir_all(raw.join("repo-oss/repodata")).unwrap();
        fs::write(raw.join("repo-oss/repodata/repomd.xml"), "").unwrap();
        assert_eq!(updates.available(Source::System), Some(vec![]));
        assert_eq!(updates.hint(SystemTime::now() + day), None);
        let hint = updates.hint(SystemTime::now() + 9 * day + day / 2).unwrap();
        assert_eq!(hint, "Package lists are 9 days old: sudo zypper refresh");
    }
}
