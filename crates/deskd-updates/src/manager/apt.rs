//! apt. Only root can refresh its lists, which Debian and Ubuntu do daily by themselves, so
//! this reads them as they are.

use std::fs;
use std::time::{Duration, SystemTime};

use super::{Entry, seconds};
use crate::packages::{Held, Pending, Waiting};
use crate::programs::{Programs, Updates};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// From when on the lists count as old, in days.
const OLD: u64 = 2;

pub fn held<P: Programs>(updates: &Updates<P>) -> Held {
    let text = updates.text(&["apt-mark", "showhold"]).unwrap_or_default();
    text.lines().map(|name| (name.to_owned(), true)).collect()
}

/// Reads lines such as "Inst bash [5.2-1] (5.2-2 Debian:12 [amd64])". New packages, which
/// others need, have no old version.
pub fn pending<P: Programs>(updates: &Updates<P>) -> Option<Pending> {
    let words = [
        "apt-get",
        "-s",
        "--ignore-hold",
        "--with-new-pkgs",
        "upgrade",
    ];
    let text = updates.text(&words)?;
    let upgrades = text.lines().filter_map(|line| {
        let (name, rest) = line.strip_prefix("Inst ")?.split_once(" [")?;
        let (_, new) = rest.split_once("] (")?;
        let version = new.split_whitespace().next()?;
        let waiting = Waiting::new(format!("{name}  {version}"));
        Some((name.to_owned(), waiting))
    });
    Some(upgrades.collect())
}

/// Its history of this month, or of the last one if this has no update yet.
pub fn history<P: Programs>(updates: &Updates<P>) -> Vec<Entry> {
    let folder = updates.root.join("var/log/apt");
    let text = fs::read(folder.join("history.log")).unwrap_or_default();
    let entries = parse(&String::from_utf8_lossy(&text));
    if entries.iter().any(|entry| entry.is_update) {
        return entries;
    }
    let old = folder.join("history.log.1.gz");
    let text = updates.text(&["zcat", &old.to_string_lossy()]);
    parse(&text.unwrap_or_default())
}

fn parse(text: &str) -> Vec<Entry> {
    let entries = text.split("\n\n").filter_map(|entry| {
        let fields = entry.lines().filter_map(|line| line.split_once(": "));
        let (mut start, mut lines, mut is_update) = (None, Vec::new(), false);
        for (name, value) in fields {
            let note = match name {
                "Start-Date" => {
                    start = seconds(value);
                    continue;
                }
                "Upgrade" => "",
                "Install" => "  (install)",
                "Downgrade" => "  (downgrade)",
                "Remove" | "Purge" => "  (remove)",
                _ => continue,
            };
            is_update |= name == "Upgrade";
            // As in: aa:amd64 (1.0, 1.1), bb:amd64 (2, automatic)
            lines.extend(value.split("), ").filter_map(|package| {
                let (name, versions) = package.split_once(" (")?;
                let versions = versions.trim_end_matches(')').split(", ");
                let versions = versions.filter(|version| *version != "automatic");
                Some(format!("{name}  {}{note}", versions.last()?))
            }));
        }
        Some(Entry {
            start: start?,
            is_update,
            lines,
        })
    });
    entries.collect()
}

/// A word on lists that nobody refreshed for days.
pub fn hint<P: Programs>(updates: &Updates<P>, now: SystemTime) -> Option<String> {
    // The files have the server's times, but each refresh uses this folder.
    let folder = updates.root.join("var/lib/apt/lists/partial");
    let refreshed = fs::metadata(folder).ok()?.modified().ok()?;
    let days = now.duration_since(refreshed).ok()?.as_secs() / DAY.as_secs();
    (days > OLD).then(|| format!("Package lists are {days} days old: sudo apt-get update"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::manager::Manager;
    use crate::packages::{Package, Source};
    use crate::programs::tests::{Fake, updates};

    macro_rules! saved {
        ($name:literal) => {
            include_str!(concat!("../../tests/data/apt/", $name))
        };
    }

    fn apt(pending: &str, held: &str, history: &str) -> (tempfile::TempDir, Updates<Fake>) {
        let (folder, mut updates) = updates();
        updates.manager = Some(Manager::Apt);
        updates.programs.say("upgrade", pending);
        updates.programs.say("showhold", held);
        let log = updates.root.join("var/log/apt");
        fs::create_dir_all(&log).unwrap();
        fs::write(log.join("history.log"), history).unwrap();
        (folder, updates)
    }

    fn find<'a>(packages: &'a [Package], key: &str) -> &'a Package {
        packages.iter().find(|package| package.key == key).unwrap()
    }

    #[test]
    fn lists_what_can_be_upgraded_and_what_is_held() {
        let (_folder, debian) = apt(saved!("debian-pending.txt"), "bash\n", "");
        let packages = debian.available(Source::System).unwrap();
        let bash = find(&packages, "bash");
        assert_eq!(bash.label, "bash  5.2.15-2+b13");
        assert!(bash.held && !bash.ticked);
        assert!(!find(&packages, "libc6").held);
        let lines = saved!("debian-pending.txt").lines();
        let count = lines.filter(|line| line.starts_with("Inst ")).count();
        assert_eq!(packages.len(), count);

        let (_folder, ubuntu) = apt(saved!("ubuntu-pending.txt"), "login\n", "");
        let packages = ubuntu.available(Source::System).unwrap();
        assert_eq!(packages.len(), 5);
        assert!(find(&packages, "login").held);
        assert_eq!(ubuntu.all_held()[0].key, "login");
    }

    #[test]
    fn new_packages_come_with_others_and_foreign_ones_keep_their_kind() {
        let text = "Inst libc6:i386 [2.36-9] (2.36-10 Debian:12 [i386]) [libc6:amd64 ]\n\
                    Inst linux-image-6.1.0-50 (6.1.176-1 Debian:12 [amd64])\nConf libc6:i386\n";
        let (_folder, updates) = apt(text, "libc6:i386\n", "");
        let packages = updates.available(Source::System).unwrap();
        assert_eq!(packages.len(), 1);
        let package = find(&packages, "libc6:i386");
        assert_eq!(package.label, "libc6:i386  2.36-10");
        assert!(package.held);
    }

    #[test]
    fn tells_no_updates_from_a_failed_check() {
        let (_folder, updates) = apt("Reading package lists...\n", "", "");
        assert_eq!(updates.available(Source::System), Some(vec![]));
        updates.programs.outputs.take();
        assert_eq!(updates.available(Source::System), None);
    }

    #[test]
    fn the_history_has_the_last_upgrade() {
        // The newest entry only installs a package, which is no update.
        let (_folder, updates) = apt("", "", saved!("debian-history.log"));
        let (update, start) = updates.last_update(0).unwrap();
        assert_eq!(start, seconds("2026-12-28 22:31:40").unwrap());
        assert!(updates.last_update(start + 1).is_none());
        let changes = updates.changes(&update);
        assert!(
            changes.contains(&"util-linux:amd64  2.38.1-5+deb12u4".to_owned()),
            "{changes:?}"
        );

        let history = "\nStart-Date: 2026-12-01  10:00:00\nCommandline: apt upgrade\n\
                       Install: new:amd64 (2-1, automatic)\n\
                       Upgrade: aa:amd64 (1:1.0, 1:1.1), bb:i386 (3, 4)\n\
                       Remove: old:amd64 (1.0)\nEnd-Date: 2026-12-01  10:00:09\n";
        let (_folder, updates) = apt("", "", history);
        let (update, _) = updates.last_update(0).unwrap();
        assert_eq!(
            updates.changes(&update),
            [
                "new:amd64  2-1  (install)",
                "aa:amd64  1:1.1",
                "bb:i386  4",
                "old:amd64  1.0  (remove)"
            ]
        );
        assert!(updates.changes("5").is_empty());
    }

    #[test]
    fn says_when_the_lists_are_old() {
        let (_folder, updates) = apt("", "", "");
        let lists = updates.root.join("var/lib/apt/lists/partial");
        assert_eq!(updates.hint(SystemTime::now()), None);
        fs::create_dir_all(lists).unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        assert_eq!(updates.hint(SystemTime::now() + day), None);
        let hint = updates.hint(SystemTime::now() + 5 * day + day / 2).unwrap();
        assert_eq!(hint, "Package lists are 5 days old: sudo apt-get update");
    }
}
