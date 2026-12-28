//! pacman. Arch doesn't support updating only some packages, so this updates all but the
//! held. Holds are IgnorePkg lines in a file of our own, which pacman.conf includes.

use std::collections::BTreeSet;
use std::fs;

use jiff::Timestamp;

use super::Entry;
use crate::packages::{Held, Pending, Waiting};
use crate::programs::{Programs, Updates};

/// The only file that system/deskd-updates changes.
const HOLDS: &str = "etc/pacman.d/deskd-holds.conf";
/// From pacman-contrib. It refreshes a copy of the lists, which needs no root.
pub const CHECK: &str = "checkupdates";

pub fn held<P: Programs>(updates: &Updates<P>) -> Held {
    let ours = fs::read_to_string(updates.root.join(HOLDS)).unwrap_or_default();
    let ours: BTreeSet<&str> = ours
        .lines()
        .filter_map(|line| line.strip_prefix("IgnorePkg = "))
        .collect();
    let all = updates.text(&["pacman-conf", "IgnorePkg"]);
    let all = all.unwrap_or_default();
    let all = all
        .lines()
        .map(|name| (name.to_owned(), ours.contains(name)));
    all.collect()
}

pub fn pending<P: Programs>(updates: &Updates<P>) -> Option<Pending> {
    let lists = updates.logs.with_file_name("deskd-pacman");
    let lists = lists.to_string_lossy();
    // 2 means that there are no updates.
    let place = format!("CHECKUPDATES_DB={lists}");
    let found = updates.programs.output(&["env", &place, CHECK], &[0, 2])?;
    // It leaves out held packages, but its lists have them. Without updates this fails.
    let words = ["pacman", "-Qu", "--dbpath", &lists];
    let ok: &[i32] = if found.trim().is_empty() {
        &[0, 1]
    } else {
        &[0]
    };
    let text = updates.programs.output(&words, ok)?;
    // As in: base 3-3 -> 3-4 [ignored]
    let upgrades = text.lines().filter_map(|line| {
        let [name, _, "->", version, rest @ ..] = &line.split(' ').collect::<Vec<_>>()[..] else {
            return None;
        };
        let waiting = Waiting {
            label: format!("{name}  {version}"),
            held: rest.contains(&"[ignored]"),
        };
        Some(((*name).to_owned(), waiting))
    });
    Some(upgrades.collect())
}

pub fn history<P: Programs>(updates: &Updates<P>) -> Vec<Entry> {
    let log = fs::read(updates.root.join("var/log/pacman.log")).unwrap_or_default();
    let mut entries: Vec<Entry> = Vec::new();
    // As in: [2026-12-28T22:37:01+0000] [ALPM] upgraded glib2 (2.90.2-1 -> 2.90.3-1)
    for line in String::from_utf8_lossy(&log).lines() {
        let Some((time, text)) = line.split_once("] [ALPM] ") else {
            continue;
        };
        if text == "transaction started" {
            let time = Timestamp::strptime("[%Y-%m-%dT%H:%M:%S%z", time);
            entries.extend(time.ok().map(|time| Entry {
                start: time.as_second(),
                is_update: false,
                lines: Vec::new(),
            }));
            continue;
        }
        let Some(entry) = entries.last_mut() else {
            continue;
        };
        let words: Vec<&str> = text.split(' ').collect();
        let [verb, name, .., version] = &words[..] else {
            continue;
        };
        let note = match *verb {
            "upgraded" => "",
            "installed" => "  (install)",
            "downgraded" => "  (downgrade)",
            "removed" => "  (remove)",
            _ => continue,
        };
        entry.is_update |= *verb == "upgraded";
        let version = version.trim_matches(['(', ')']);
        entry.lines.push(format!("{name}  {version}{note}"));
    }
    entries
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::manager::Manager;
    use crate::packages::{Package, Source};
    use crate::programs::tests::{Fake, updates};

    const PENDING: &str = include_str!("../../tests/data/pacman/pending.txt");
    const LOG: &str = include_str!("../../tests/data/pacman/pacman.log");

    fn pacman() -> (tempfile::TempDir, Updates<Fake>) {
        let (folder, mut updates) = updates();
        updates.manager = Some(Manager::Pacman);
        fs::create_dir_all(updates.root.join("var/log")).unwrap();
        fs::write(updates.root.join("var/log/pacman.log"), LOG).unwrap();
        (folder, updates)
    }

    fn hold(updates: &Updates<Fake>, names: &str) {
        fs::create_dir_all(updates.root.join("etc/pacman.d")).unwrap();
        fs::write(updates.root.join(HOLDS), names).unwrap();
    }

    #[test]
    fn lists_held_packages_too() {
        let (_folder, updates) = pacman();
        updates
            .programs
            .say("checkupdates", "glib2 2.90.2-1 -> 2.90.3-1\n");
        updates.programs.say("-Qu --dbpath", PENDING);
        updates
            .programs
            .say("pacman-conf IgnorePkg", "base\nglibc\nbase\n");
        hold(&updates, "# note\n[options]\nIgnorePkg = base\n");
        let packages = updates.available(Source::System).unwrap();
        assert_eq!(packages.len(), PENDING.lines().count());
        let find = |key: &str| packages.iter().find(|p| p.key == key).unwrap();
        let base = find("base");
        assert_eq!(base.label, "base  3-4");
        assert!(base.held && !base.fixed && !base.ticked);
        assert_eq!(find("glib2").label, "glib2  2.90.3-1");
        assert!(find("glib2").ticked);

        // The menu can only release what it held.
        let held = updates.all_held();
        let fixed = |package: &Package| (package.key.clone(), package.fixed);
        let held: Vec<_> = held.iter().map(fixed).collect();
        assert_eq!(
            held,
            [("base".to_owned(), false), ("glibc".to_owned(), true)]
        );
        hold(&updates, "[options]\n");
        assert!(updates.available(Source::System).unwrap()[0].fixed);
    }

    #[test]
    fn tells_no_updates_from_a_failed_check() {
        let (_folder, updates) = pacman();
        assert_eq!(updates.available(Source::System), None);
        updates.programs.say("checkupdates", "");
        updates.programs.say("-Qu --dbpath", "");
        updates.programs.statuses.replace(vec![("-Qu", 1)]);
        assert_eq!(updates.available(Source::System), Some(vec![]));
        // There are updates, so it can't be that none are listed.
        updates.programs.outputs.take();
        updates.programs.say("checkupdates", "a 1-1 -> 1-2\n");
        updates.programs.say("-Qu --dbpath", "");
        assert_eq!(updates.available(Source::System), None);
    }

    #[test]
    fn the_history_has_the_last_upgrade() {
        let (_folder, updates) = pacman();
        let (update, start) = updates.last_update(0).unwrap();
        assert_eq!(start, 1_798_497_420); // 2026-12-28 22:37:00 UTC
        assert!(
            updates.last_update(start + 1).is_none(),
            "one was only removed then"
        );
        assert_eq!(
            updates.changes(&update),
            ["glib2  2.90.3-1", "iproute2  7.4.0-1"]
        );
    }
}
