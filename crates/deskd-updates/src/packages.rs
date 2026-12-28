//! What can be updated, what is held, and what the ticks mean.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io;

use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use serde_json::Value;

use crate::programs::{Programs, Updates};

/// The timer of automatic updates, and what it runs.
pub const TIMER: &str = "dnf5-automatic.timer";
const AUTOMATIC: &str = "dnf5-automatic.service";
/// What system/update-holds installs with.
pub const MANUAL: &str = "dnf-manual-update.service";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Source {
    Dnf,
    Flatpak,
}

impl Source {
    pub const ALL: [Self; 2] = [Self::Dnf, Self::Flatpak];

    /// Its name in commands.
    pub fn word(self) -> &'static str {
        match self {
            Self::Dnf => "dnf",
            Self::Flatpak => "flatpak",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Dnf => "System",
            Self::Flatpak => "Flatpak",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub source: Source,
    /// The name of a dnf package, or a Flatpak ref.
    pub key: String,
    pub label: String,
    pub held: bool,
    pub ticked: bool,
}

/// Something to do with a package: install, hold or release.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub action: Action,
    pub source: Source,
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Install,
    Hold,
    Release,
}

impl Action {
    fn word(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Hold => "hold",
            Self::Release => "release",
        }
    }
}

impl Step {
    pub fn words(&self) -> [&str; 3] {
        [self.action.word(), self.source.word(), &self.key]
    }

    /// Read what `words` gave, for all steps in a row. None: that's not steps.
    pub fn parse_all(words: &[String]) -> Option<Vec<Self>> {
        let steps = words.chunks(3).map(|words| {
            let [action, source, key] = words else {
                return None;
            };
            let actions = [Action::Install, Action::Hold, Action::Release];
            Some(Self {
                action: actions.into_iter().find(|a| a.word() == action)?,
                source: Source::ALL.into_iter().find(|s| s.word() == source)?,
                key: key.clone(),
            })
        });
        steps.collect::<Option<Vec<_>>>().filter(|s| !s.is_empty())
    }
}

/// What applying the ticks would do. None: nothing.
pub fn action_text(packages: &[Package], releasing: bool) -> Option<String> {
    let (all, ticked) = (
        packages.len(),
        packages.iter().filter(|package| package.ticked).count(),
    );
    if releasing {
        (ticked > 0).then(|| format!("Release {ticked} of {all}"))
    } else if ticked > 0 {
        Some(format!("Install {ticked} of {all}"))
    } else if packages.iter().any(|package| !package.held) {
        Some(format!("Hold all {all} without installing"))
    } else {
        None
    }
}

pub fn plan(packages: &[Package], releasing: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    for package in packages {
        let mut step = |action| {
            steps.push(Step {
                action,
                source: package.source,
                key: package.key.clone(),
            });
        };
        if package.ticked && package.held {
            step(Action::Release);
        }
        if package.ticked && !releasing {
            step(Action::Install);
        }
        if !package.ticked && !package.held {
            step(Action::Hold);
        }
    }
    steps
}

/// Names or refs, with the text to show.
type Pending = BTreeMap<String, String>;

/// Held while an update runs.
pub(crate) struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file isn't enough while a program that was just being started still
        // has it open.
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

impl<P: Programs> Updates<P> {
    pub(crate) fn text(&self, words: &[&str]) -> Option<String> {
        self.programs.output(words, &[0])
    }

    fn held(&self, source: Source) -> BTreeSet<String> {
        let text = match source {
            Source::Dnf => self.text(&["dnf5", "-q", "versionlock", "list"]),
            Source::Flatpak => self.text(&["flatpak", "mask", "--system"]),
        };
        let text = text.unwrap_or_default();
        let lines = text.lines().filter_map(|line| match source {
            Source::Dnf => line.strip_prefix("Package name: "),
            Source::Flatpak => Some(line.trim()).filter(|line| {
                let is_ref = line.starts_with("app/") || line.starts_with("runtime/");
                is_ref && !line.contains(char::is_whitespace)
            }),
        });
        lines.map(str::to_owned).collect()
    }

    /// None: the check failed.
    fn check_upgrade(&self, options: &[&str]) -> Option<Pending> {
        let words = [&["dnf5", "-q"], options, &["check-upgrade", "--json"]].concat();
        // 100 means that there are updates.
        let text = self.programs.output(&words, &[0, 100])?;
        if text.trim().is_empty() {
            return Some(Pending::new());
        }
        let found: Value = serde_json::from_str(&text).ok()?;
        let upgrades = found["upgrades"].as_array().into_iter().flatten();
        // Holds apply to every architecture of a package, so show each name once.
        let upgrades = upgrades.filter_map(|package| {
            let (name, version) = (package["name"].as_str()?, package["evr"].as_str()?);
            Some((name.to_owned(), format!("{name}  {version}")))
        });
        Some(upgrades.collect())
    }

    fn pending_dnf(&self) -> Option<Pending> {
        let mut pending = self.check_upgrade(&[])?;
        let held = self.held(Source::Dnf);
        if !held.is_empty() {
            // dnf leaves held packages out. disable_excludes brings them back, but also
            // ignores the packages that a repo is limited to, so take only held names.
            let all = self.check_upgrade(&["--setopt=disable_excludes=*"])?;
            pending.extend(all.into_iter().filter(|(name, _)| held.contains(name)));
        }
        Some(pending)
    }

    fn pending_flatpak(&self) -> Option<Pending> {
        let columns = "--columns=ref,commit,name,version";
        let text = self.text(&["flatpak", "remote-ls", "--updates", columns])?;
        let mut pending = Pending::new();
        for line in text.lines() {
            let mut fields = line.split('\t').chain(["", "", "", ""]);
            let mut next = || fields.next().unwrap_or_default();
            let (key, commit, name, version) = (next(), next(), next(), next());
            if commit.is_empty() {
                continue;
            }
            // Refs from OCI remotes (fedora) are always listed, because their local commit
            // differs from the remote one. The Alt-id holds the remote commit.
            let info = self.text(&["flatpak", "info", key]).unwrap_or_default();
            let mut lines = info.lines().map(str::trim);
            let remote = lines.find_map(|line| line.strip_prefix("Alt-id: "));
            if !remote.is_some_and(|remote| remote.starts_with(commit)) {
                let label = format!("{name}  {version}");
                pending.insert(key.to_owned(), label.trim_end().to_owned());
            }
        }
        Some(pending)
    }

    /// The updates of a source. None: the check failed.
    pub fn available(&self, source: Source) -> Option<Vec<Package>> {
        let pending = match source {
            Source::Dnf => self.pending_dnf(),
            Source::Flatpak => self.pending_flatpak(),
        }?;
        let held = if pending.is_empty() {
            BTreeSet::new()
        } else {
            self.held(source)
        };
        let packages = pending.into_iter().map(|(key, label)| {
            let held = held.contains(&key);
            Package {
                source,
                key,
                label,
                held,
                ticked: !held,
            }
        });
        Some(packages.collect())
    }

    pub fn all_held(&self) -> Vec<Package> {
        let held = Source::ALL.into_iter().flat_map(|source| {
            self.held(source).into_iter().map(move |key| Package {
                source,
                label: key.clone(),
                key,
                held: true,
                ticked: false,
            })
        });
        held.collect()
    }

    pub fn is_automatic(&self) -> bool {
        let words = ["systemctl", "is-enabled", "--quiet", TIMER];
        self.programs
            .status(&words, None)
            .is_ok_and(|code| code == 0)
    }

    /// The lock, which lasts until it is dropped. None: an update has it.
    pub(crate) fn lock(&self) -> io::Result<Option<Lock>> {
        let file = File::create(&self.lock)?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Lock(file))),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn is_running(&self) -> bool {
        // Its exit status only says whether all of them are active.
        let any: Vec<i32> = (0..=255).collect();
        let words = ["systemctl", "is-active", MANUAL, AUTOMATIC];
        let states = self.programs.output(&words, &any).unwrap_or_default();
        let mut states = states.split_whitespace();
        states.any(|state| ["active", "activating"].contains(&state))
            || matches!(self.lock(), Ok(None))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::programs::tests::updates;

    fn package(source: Source, key: &str, label: &str, held: bool) -> Package {
        Package {
            source,
            key: key.into(),
            label: label.into(),
            held,
            ticked: !held,
        }
    }

    fn upgrades(names: &[(&str, &str)]) -> String {
        let upgrades = names
            .iter()
            .map(|(name, version)| json!({"name": name, "arch": "noarch", "evr": version}));
        json!({"upgrades": upgrades.collect::<Vec<_>>()}).to_string()
    }

    use Source::*;

    #[test]
    fn dnf_shows_each_name_once_and_marks_held() {
        let (_folder, updates) = updates();
        let say = |command, text: &str| updates.programs.say(command, text);
        let all = upgrades(&[("bb", "3-1"), ("aa", "2-1"), ("aa", "2-1")]);
        say("check-upgrade", &all);
        say("versionlock list", "# note\nPackage name: bb\nevr = 1\n");
        assert_eq!(
            updates.available(Dnf).unwrap(),
            [
                package(Dnf, "aa", "aa  2-1", false),
                package(Dnf, "bb", "bb  3-1", true)
            ]
        );
    }

    #[test]
    fn the_unfiltered_list_only_adds_held_packages() {
        let (_folder, updates) = updates();
        let say = |command, text: &str| updates.programs.say(command, text);
        // The first match counts, so the more specific one comes first.
        let all = upgrades(&[("aa", "1"), ("held", "1"), ("limited", "1")]);
        say("disable_excludes=* check-upgrade", &all);
        say("check-upgrade", &upgrades(&[("aa", "1")]));
        say("versionlock list", "Package name: held\n");
        assert_eq!(
            updates.available(Dnf).unwrap(),
            [
                package(Dnf, "aa", "aa  1", false),
                package(Dnf, "held", "held  1", true)
            ]
        );
    }

    #[test]
    fn tells_no_updates_from_a_failed_check() {
        for text in ["", "{}", "{\"upgrades\":[]}"] {
            let (_folder, updates) = updates();
            updates.programs.say("check-upgrade", text);
            assert_eq!(updates.available(Dnf), Some(vec![]));
        }
        let (_folder, updates) = updates();
        assert_eq!(updates.available(Dnf), None);
        assert_eq!(updates.available(Flatpak), None);
        updates.programs.say("check-upgrade", "no JSON");
        assert_eq!(updates.available(Dnf), None);
    }

    #[test]
    fn flatpak_skips_what_is_current() {
        let (_folder, updates) = updates();
        let say = |command, text: &str| updates.programs.say(command, text);
        say(
            "remote-ls",
            "app/o.Same/x/s\taaa1\tSame\t1\napp/o.New/x/s\tbbb2\tNew\t2\n\
             runtime/o.No/x/s\tccc3\tNoAlt\t\napp/o.None/x/s\t\tNone\t1\n",
        );
        say("info app/o.Same", "  Commit: zzz\n  Alt-id: aaa1999\n");
        say("info app/o.New", "  Alt-id: zzz999\n");
        say("mask", "Masked:\n  runtime/o.No/x/s\n");
        assert_eq!(
            updates.available(Flatpak).unwrap(),
            [
                package(Flatpak, "app/o.New/x/s", "New  2", false),
                package(Flatpak, "runtime/o.No/x/s", "NoAlt", true)
            ]
        );
        let held = updates.all_held();
        assert_eq!((held.len(), held[0].ticked), (1, false));
    }

    #[test]
    fn plans() {
        let mut packages = [
            package(Dnf, "aa", "aa 2", false),
            package(Dnf, "hh", "hh 4", true),
            package(Flatpak, "app/o.N/x/s", "N 2", false),
        ];
        assert_eq!(action_text(&packages, false).unwrap(), "Install 2 of 3");
        (packages[0].ticked, packages[1].ticked) = (false, true);
        let steps = plan(&packages, false);
        let words: Vec<String> = steps
            .iter()
            .flat_map(Step::words)
            .map(str::to_owned)
            .collect();
        assert_eq!(
            words.join(" "),
            "hold dnf aa release dnf hh install dnf hh install flatpak app/o.N/x/s"
        );
        assert_eq!(Step::parse_all(&words), Some(steps));
        assert_eq!(Step::parse_all(&words[1..]), None);
        assert_eq!(Step::parse_all(&[]), None);

        packages
            .iter_mut()
            .for_each(|package| package.ticked = false);
        let text = action_text(&packages, false).unwrap();
        assert_eq!(text, "Hold all 3 without installing");
        // It is held already.
        assert_eq!(action_text(&packages[1..2], false), None);
        assert_eq!(action_text(&packages, true), None);
        assert_eq!(action_text(&[], false), None);
    }

    #[test]
    fn releasing_installs_nothing() {
        let mut packages = [package(Dnf, "a", "a", true), package(Dnf, "b", "b", true)];
        packages[0].ticked = true;
        let steps = plan(&packages, true);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].words(), ["release", "dnf", "a"]);
    }

    #[test]
    fn notices_a_running_update() {
        for (states, running) in [
            ("inactive\ninactive\n", false),
            ("inactive\nactivating\n", true),
        ] {
            let (_folder, updates) = updates();
            updates.programs.say("is-active", states);
            assert_eq!(updates.is_running(), running);
        }
        let (_folder, updates) = updates();
        let lock = updates.lock().unwrap().unwrap();
        assert!(updates.is_running());
        // A program that another thread starts just now has the file open too for a moment.
        let _copy = lock.0.try_clone().unwrap();
        drop(lock);
        assert!(!updates.is_running());
    }
}
