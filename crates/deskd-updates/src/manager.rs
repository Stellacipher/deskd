//! The package managers that deskd knows, and which one this system uses.

mod dnf;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::packages::Pending;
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

/// What is asked of the package manager.
impl<P: Programs> Updates<P> {
    /// None: the check failed.
    pub(crate) fn pending_system(&self) -> Option<Pending> {
        match self.manager? {
            Manager::Dnf => dnf::pending(self),
            _ => None,
        }
    }

    pub(crate) fn held_system(&self) -> BTreeSet<String> {
        match self.manager {
            Some(Manager::Dnf) => dnf::held(self),
            _ => BTreeSet::new(),
        }
    }

    /// What names the newest update since then, and when it started, both times in seconds.
    pub(crate) fn last_update(&self, since: i64) -> Option<(String, i64)> {
        match self.manager? {
            Manager::Dnf => dnf::last_update(self, since),
            _ => None,
        }
    }

    /// The packages that this update changed.
    pub(crate) fn changes(&self, update: &str) -> Vec<String> {
        match self.manager {
            Some(Manager::Dnf) => dnf::changes(self, update),
            _ => Vec::new(),
        }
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
    fn images_have_none() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("run")).unwrap();
        fs::write(root.path().join("run/ostree-booted"), "").unwrap();
        assert_eq!(Manager::find(root.path(), |_| true), None);
    }
}
