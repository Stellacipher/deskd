//! The package managers that deskd knows, and which one this system uses.

mod apt;
mod dnf;
mod pacman;
mod zypper;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::packages::{Held, Pending};
use crate::programs::{Programs, Updates};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Manager {
    Dnf,
    Apt,
    Pacman,
    Zypper,
}

impl Manager {
    /// The one that this system uses. Others can be installed next to it, such as dnf on
    /// Debian. None: deskd doesn't know it, or the system updates as a whole image.
    pub fn find(root: &Path, exists: impl Fn(&str) -> bool) -> Option<Self> {
        if root.join("run/ostree-booted").exists() {
            return None;
        }
        let release = fs::read_to_string(root.join("etc/os-release")).unwrap_or_default();
        let value = |key: &str| {
            let mut lines = release.lines();
            let value = lines.find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
            value.unwrap_or_default().trim_matches(['"', '\''])
        };
        let names = [value("ID"), value("ID_LIKE")];
        let mut names = names.iter().flat_map(|names| names.split_whitespace());
        let is_here = |manager: &Self| exists(manager.program());
        let own = names.find_map(|name| Self::of(name).filter(is_here));
        own.or_else(|| Self::ALL.into_iter().find(is_here))
    }

    const ALL: [Self; 4] = [Self::Dnf, Self::Apt, Self::Pacman, Self::Zypper];

    fn program(self) -> &'static str {
        match self {
            Self::Dnf => "dnf5",
            Self::Apt => "apt-get",
            Self::Pacman => "pacman",
            Self::Zypper => "zypper",
        }
    }

    /// That of a distribution, by its name in os-release. system/deskd-updates has the
    /// same list.
    fn of(distribution: &str) -> Option<Self> {
        Some(match distribution {
            "fedora" | "rhel" | "centos" => Self::Dnf,
            "debian" | "ubuntu" => Self::Apt,
            "arch" => Self::Pacman,
            "suse" | "opensuse" => Self::Zypper,
            _ => return None,
        })
    }
}

/// An entry of a package manager's history.
pub struct Entry {
    /// In seconds, which also name it.
    start: i64,
    /// Whether it updated something, not only installed or removed.
    is_update: bool,
    lines: Vec<String>,
}

/// From when on the lists of packages count as old.
const OLD: Duration = Duration::from_secs(2 * DAY);
const DAY: u64 = 24 * 60 * 60;

/// When a file last changed in any way. Refreshed lists have the server's times, but this
/// also changes if a refresh finds nothing new, and doesn't if it fails.
fn touched(file: &Path) -> Option<SystemTime> {
    let seconds = fs::metadata(file).ok()?.ctime();
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.try_into().ok()?))
}

fn files(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files.map(|file| file.path())
}

/// A time as logs have it, such as "2026-12-28  22:31:40", in seconds.
fn seconds(text: &str) -> Option<i64> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let time = DateTime::strptime("%Y-%m-%d %H:%M:%S", words.join(" ")).ok()?;
    let time = TimeZone::system().to_zoned_datetime(time).ok()?;
    Some(time.timestamp().as_second())
}

/// What is asked of the package manager.
impl<P: Programs> Updates<P> {
    /// None: the check failed.
    pub(crate) fn pending_system(&self) -> Option<Pending> {
        match self.manager? {
            Manager::Dnf => dnf::pending(self),
            Manager::Apt => apt::pending(self),
            Manager::Pacman => pacman::pending(self),
            Manager::Zypper => zypper::pending(self),
        }
    }

    pub(crate) fn held_system(&self) -> Held {
        match self.manager {
            Some(Manager::Dnf) => dnf::held(self),
            Some(Manager::Apt) => apt::held(self),
            Some(Manager::Pacman) => pacman::held(self),
            Some(Manager::Zypper) => zypper::held(self),
            None => Held::new(),
        }
    }

    /// What names the newest update since then, and when it started, both times in seconds.
    pub(crate) fn last_update(&self, since: i64) -> Option<(String, i64)> {
        if self.manager? == Manager::Dnf {
            return dnf::last_update(self, since);
        }
        let entries = self.history().into_iter().rev();
        let mut updates = entries.filter(|entry| entry.is_update && entry.start >= since);
        updates
            .next()
            .map(|entry| (entry.start.to_string(), entry.start))
    }

    /// The packages that this update changed.
    pub(crate) fn changes(&self, update: &str) -> Vec<String> {
        if self.manager == Some(Manager::Dnf) {
            return dnf::changes(self, update);
        }
        let entries = self.history().into_iter();
        let same = entries.filter(|entry| entry.start.to_string() == update);
        same.flat_map(|entry| entry.lines).collect()
    }

    /// Oldest first. dnf has its own way to look things up.
    fn history(&self) -> Vec<Entry> {
        match self.manager {
            Some(Manager::Apt) => apt::history(self),
            Some(Manager::Pacman) => pacman::history(self),
            Some(Manager::Zypper) => zypper::history(self),
            Some(Manager::Dnf) | None => Vec::new(),
        }
    }

    /// Whether an update takes everything that isn't held. Rolling distributions don't
    /// support updating only some packages.
    pub(crate) fn updates_all(&self) -> bool {
        match self.manager {
            Some(Manager::Pacman) => true,
            Some(Manager::Zypper) => {
                let release = fs::read_to_string(self.root.join("etc/os-release"));
                release.is_ok_and(|text| text.contains("opensuse-tumbleweed"))
            }
            _ => false,
        }
    }

    /// A program that is missing to check for updates, by its package.
    pub(crate) fn missing(&self, exists: impl Fn(&str) -> bool) -> Option<&'static str> {
        if self.manager != Some(Manager::Pacman) {
            return None;
        }
        // The first needs the second, but comes without it.
        let programs = [(pacman::CHECK, "pacman-contrib"), ("fakeroot", "fakeroot")];
        let mut missing = programs.into_iter().filter(|(program, _)| !exists(program));
        missing.next().map(|(_, package)| package)
    }

    /// Whether deskd can update by itself here. Arch wants someone to watch its updates.
    pub(crate) fn can_be_automatic(&self) -> bool {
        self.manager != Some(Manager::Pacman) && !self.sources.is_empty()
    }

    /// Automatic updates that the distribution brings and that are on.
    pub(crate) fn others(&self) -> Option<&'static str> {
        let is_enabled = |timer| {
            let words = ["systemctl", "is-enabled", "--quiet", timer];
            let status = self.programs.status(&words, None);
            status.is_ok_and(|code| code == 0)
        };
        match self.manager? {
            Manager::Dnf => is_enabled("dnf5-automatic.timer").then_some("dnf5-automatic"),
            Manager::Apt => {
                let setting = ["apt-config", "dump", "APT::Periodic::Unattended-Upgrade"];
                let is_set = self.text(&setting).is_some_and(|text| {
                    let value = text.split('"').nth(1);
                    value.is_some_and(|value| !["", "0"].contains(&value))
                });
                (is_set && is_enabled("apt-daily-upgrade.timer")).then_some("unattended-upgrades")
            }
            Manager::Pacman | Manager::Zypper => None,
        }
    }

    /// A word on lists of packages that nobody refreshed for days, for package managers
    /// where only root can do that.
    pub(crate) fn hint(&self, now: SystemTime) -> Option<String> {
        let (has_lists, refreshed, command) = match self.manager? {
            Manager::Apt => (apt::has_lists(self), apt::refreshed(self), "apt-get update"),
            Manager::Zypper => (
                zypper::has_lists(self),
                zypper::refreshed(self),
                "zypper refresh",
            ),
            Manager::Dnf | Manager::Pacman => return None,
        };
        if !has_lists {
            return Some(format!("Package lists are missing: sudo {command}"));
        }
        let age = now.duration_since(refreshed?).ok()?;
        let days = age.as_secs() / DAY;
        (age > OLD).then(|| format!("Package lists are {days} days old: sudo {command}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(release: &str, programs: &[&str]) -> Option<Manager> {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("etc")).unwrap();
        fs::write(root.path().join("etc/os-release"), release).unwrap();
        Manager::find(root.path(), |program| programs.contains(&program))
    }

    #[test]
    fn finds_the_one_that_the_system_uses() {
        use Manager::*;
        let all = ["dnf5", "apt-get", "pacman", "zypper"];
        for (release, manager) in [
            ("NAME=Fedora\nID=fedora\n", Dnf),
            ("ID=debian\n", Apt),
            ("ID=ubuntu\nID_LIKE=debian\n", Apt),
            ("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n", Apt),
            ("ID=arch\n", Pacman),
            ("ID=endeavouros\nID_LIKE='arch'\n", Pacman),
            (
                "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
                Zypper,
            ),
        ] {
            assert_eq!(found(release, &all), Some(manager), "{release}");
        }
    }

    #[test]
    fn an_unknown_system_uses_what_is_there() {
        assert_eq!(found("ID=other\n", &["pacman"]), Some(Manager::Pacman));
        assert_eq!(found("", &["zypper"]), Some(Manager::Zypper));
        // Such as Fedora with only the old dnf.
        assert_eq!(found("ID=fedora\n", &[]), None);
        let nowhere = Path::new("/nonexistent");
        assert_eq!(Manager::find(nowhere, |_| true), Some(Manager::Dnf));
    }

    #[test]
    fn rolling_distributions_update_everything() {
        let (_folder, mut updates) = crate::programs::tests::updates();
        fs::create_dir_all(updates.root.join("etc")).unwrap();
        for (manager, id, all) in [
            (Manager::Dnf, "fedora", false),
            (Manager::Apt, "debian", false),
            (Manager::Pacman, "arch", true),
            (Manager::Zypper, "opensuse-leap", false),
            (Manager::Zypper, "opensuse-tumbleweed", true),
        ] {
            fs::write(
                updates.root.join("etc/os-release"),
                format!("ID=\"{id}\"\n"),
            )
            .unwrap();
            updates.manager = Some(manager);
            assert_eq!(updates.updates_all(), all, "{id}");
        }
        assert_eq!(updates.missing(|_| false), None);
        updates.manager = Some(Manager::Pacman);
        assert_eq!(updates.missing(|_| false), Some("pacman-contrib"));
        // It needs this, but only as an optional package.
        let has = |programs: &'static [&str]| move |program: &str| programs.contains(&program);
        assert_eq!(updates.missing(has(&["checkupdates"])), Some("fakeroot"));
        assert_eq!(updates.missing(has(&["checkupdates", "fakeroot"])), None);
    }

    #[test]
    fn finds_other_automatic_updates() {
        let (_folder, mut updates) = crate::programs::tests::updates();
        assert_eq!(updates.others(), Some("dnf5-automatic"));
        updates.manager = Some(Manager::Apt);
        assert_eq!(updates.others(), None);
        let setting = "APT::Periodic::Unattended-Upgrade";
        for (value, others) in [("0", None), ("1", Some("unattended-upgrades"))] {
            updates.programs.outputs.take();
            updates
                .programs
                .say("apt-config", &format!("{setting} \"{value}\";\n"));
            assert_eq!(updates.others(), others);
        }
        updates.programs.statuses.replace(vec![("is-enabled", 1)]);
        assert_eq!(updates.others(), None);
        assert!(updates.can_be_automatic());
        updates.manager = Some(Manager::Pacman);
        assert!(!updates.can_be_automatic());
    }

    #[test]
    fn images_have_none() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("run")).unwrap();
        fs::write(root.path().join("run/ostree-booted"), "").unwrap();
        assert_eq!(Manager::find(root.path(), |_| true), None);
    }
}
