//! What can be updated, what is held, and what the ticks mean.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::time::{Duration, Instant};
use std::{io, thread};

use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;

use crate::programs::{Programs, Updates};

/// The timer of automatic updates, and what it runs.
pub const TIMER: &str = "deskd-updates.timer";
const AUTOMATIC: &str = "deskd-updates.service";
/// What system/deskd-updates installs with.
const MANUAL: &str = "deskd-update.service";

/// `is_running` takes the lock for a moment, which must not stop an update.
const LOCK_TIME: Duration = Duration::from_millis(500);

/// What the keys of Flatpaks start with that are only installed for the user.
const OF_USER: &str = "user:";

/// The option for the installation that a Flatpak's key is about, and its ref.
pub(crate) fn installation(key: &str) -> (&'static str, &str) {
    match key.strip_prefix(OF_USER) {
        Some(name) => ("--user", name),
        None => ("--system", key),
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Source {
    System,
    Flatpak,
}

impl Source {
    pub const ALL: [Self; 2] = [Self::System, Self::Flatpak];

    /// Its name in commands.
    pub fn word(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Flatpak => "flatpak",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Flatpak => "Flatpak",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub source: Source,
    /// The name of a package, or a Flatpak ref, with "user:" before the user's own.
    pub key: String,
    pub label: String,
    pub held: bool,
    /// Held in a way that can't be released from here.
    pub fixed: bool,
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

/// An update that isn't installed yet.
pub struct Waiting {
    /// The text to show.
    pub label: String,
    /// Whether the list itself says that it is held.
    pub held: bool,
}

impl Waiting {
    pub fn new(label: String) -> Self {
        Self { label, held: false }
    }
}

/// By name or ref.
pub type Pending = BTreeMap<String, Waiting>;

/// What is held, by name or ref, and whether it can be released from here.
pub type Held = BTreeMap<String, bool>;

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

    fn held(&self, source: Source) -> Held {
        if source == Source::System {
            return self.held_system();
        }
        let mut held = Held::new();
        for start in ["", OF_USER] {
            let text = self.text(&["flatpak", "mask", installation(start).0]);
            let text = text.unwrap_or_default();
            let lines = text.lines().map(str::trim).filter(|line| {
                let is_ref = line.starts_with("app/") || line.starts_with("runtime/");
                is_ref && !line.contains(char::is_whitespace)
            });
            held.extend(lines.map(|line| (format!("{start}{line}"), true)));
        }
        held
    }

    fn pending_flatpak(&self) -> Option<Pending> {
        let mut pending = self.pending_flatpak_in("")?;
        pending.extend(self.pending_flatpak_in(OF_USER)?);
        Some(pending)
    }

    /// Of one installation, given as what its keys start with.
    fn pending_flatpak_in(&self, start: &str) -> Option<Pending> {
        let option = installation(start).0;
        let columns = "--columns=ref,commit,name,version";
        let text = self.text(&["flatpak", "remote-ls", option, "--updates", columns])?;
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
            let info = self.text(&["flatpak", "info", option, key]);
            let info = info.unwrap_or_default();
            let mut lines = info.lines().map(str::trim);
            let remote = lines.find_map(|line| line.strip_prefix("Alt-id: "));
            if !remote.is_some_and(|remote| remote.starts_with(commit)) {
                let label = format!("{name}  {version}");
                let mut label = label.trim_end().to_owned();
                if start == OF_USER {
                    label += " (user)";
                }
                pending.insert(format!("{start}{key}"), Waiting::new(label));
            }
        }
        Some(pending)
    }

    /// The updates of a source. None: the check failed.
    pub fn available(&self, source: Source) -> Option<Vec<Package>> {
        let pending = match source {
            Source::System => self.pending_system(),
            Source::Flatpak => self.pending_flatpak(),
        }?;
        let held = if pending.is_empty() {
            Held::new()
        } else {
            self.held(source)
        };
        let packages = pending.into_iter().map(|(key, waiting)| {
            let known = held.get(&key);
            let held = waiting.held || known.is_some();
            Package {
                source,
                label: waiting.label,
                held,
                fixed: held && known != Some(&true),
                ticked: !held,
                key,
            }
        });
        Some(packages.collect())
    }

    pub fn all_held(&self) -> Vec<Package> {
        let held = self.sources.iter().flat_map(|&source| {
            self.held(source)
                .into_iter()
                .map(move |(key, can_release)| Package {
                    source,
                    label: key.clone(),
                    key,
                    held: true,
                    fixed: !can_release,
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
        if let Some(folder) = self.lock.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock)?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Lock(file))),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The lock, also if something else has it for only a moment.
    pub(crate) fn lock_soon(&self) -> io::Result<Option<Lock>> {
        let start = Instant::now();
        loop {
            let lock = self.lock()?;
            if lock.is_some() || start.elapsed() >= LOCK_TIME {
                return Ok(lock);
            }
            thread::sleep(Duration::from_millis(20));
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
            fixed: false,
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
            updates.available(System).unwrap(),
            [
                package(System, "aa", "aa  2-1", false),
                package(System, "bb", "bb  3-1", true)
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
            updates.available(System).unwrap(),
            [
                package(System, "aa", "aa  1", false),
                package(System, "held", "held  1", true)
            ]
        );
    }

    #[test]
    fn tells_no_updates_from_a_failed_check() {
        for text in ["", "{}", "{\"upgrades\":[]}"] {
            let (_folder, updates) = updates();
            updates.programs.say("check-upgrade", text);
            assert_eq!(updates.available(System), Some(vec![]));
        }
        let (_folder, updates) = updates();
        assert_eq!(updates.available(System), None);
        assert_eq!(updates.available(Flatpak), None);
        updates.programs.say("check-upgrade", "no JSON");
        assert_eq!(updates.available(System), None);
    }

    #[test]
    fn flatpak_skips_what_is_current() {
        let (_folder, updates) = updates();
        let say = |command, text: &str| updates.programs.say(command, text);
        say("remote-ls --user", "");
        say(
            "remote-ls",
            "app/o.Same/x/s\taaa1\tSame\t1\napp/o.New/x/s\tbbb2\tNew\t2\n\
             runtime/o.No/x/s\tccc3\tNoAlt\t\napp/o.None/x/s\t\tNone\t1\n",
        );
        say(
            "info --system app/o.Same",
            "  Commit: zzz\n  Alt-id: aaa1999\n",
        );
        say("info --system app/o.New", "  Alt-id: zzz999\n");
        say("mask --system", "Masked:\n  runtime/o.No/x/s\n");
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
    fn flatpaks_of_the_user_have_holds_of_their_own() {
        let (_folder, updates) = updates();
        let say = |command, text: &str| updates.programs.say(command, text);
        say("remote-ls --system", "app/o.A/x/s\tb2\tA\t2\n");
        say(
            "remote-ls --user",
            "app/o.A/x/s\tb2\tA\t2\napp/o.B/x/s\tb2\tB\t2\n",
        );
        say("mask --system", "");
        say("mask --user", "Masked:\n  app/o.A/x/s\n");
        assert_eq!(
            updates.available(Flatpak).unwrap(),
            [
                package(Flatpak, "app/o.A/x/s", "A  2", false),
                package(Flatpak, "user:app/o.A/x/s", "A  2 (user)", true),
                package(Flatpak, "user:app/o.B/x/s", "B  2 (user)", false),
            ]
        );
        let held = updates.all_held();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].key, "user:app/o.A/x/s");
    }

    #[test]
    fn plans() {
        let mut packages = [
            package(System, "aa", "aa 2", false),
            package(System, "hh", "hh 4", true),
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
            "hold system aa release system hh install system hh install flatpak app/o.N/x/s"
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
        let mut packages = [
            package(System, "a", "a", true),
            package(System, "b", "b", true),
        ];
        packages[0].ticked = true;
        let steps = plan(&packages, true);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].words(), ["release", "system", "a"]);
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

    #[test]
    fn asking_whether_an_update_runs_does_not_stop_one() {
        let (_folder, updates) = updates();
        // As while `is_running` looks, but for longer.
        let looking = updates.lock().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                drop(looking);
            });
            assert!(updates.lock_soon().unwrap().is_some());
        });
    }
}
