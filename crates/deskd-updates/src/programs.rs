//! The programs that do the work, and the files around them.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, io};

use anyhow::{Context, Result};
use deskd_core::command::exists;
use deskd_core::paths::Paths;

use crate::manager::Manager;
use crate::packages::Source;

/// Runs programs. Tests have another one.
pub trait Programs {
    /// What a program printed. None: it failed, so its exit status isn't one of `ok`.
    fn output(&self, words: &[&str], ok: &[i32]) -> Option<String>;
    /// Run a program and return its exit status. What it prints is added to `log`.
    fn status(&self, words: &[&str], log: Option<&Path>) -> Result<i32>;
}

#[derive(Clone)]
pub struct Real;

fn command(words: &[&str]) -> Command {
    let mut command = Command::new(words[0]);
    // Their output gets read here, so it must not be translated.
    command.args(&words[1..]).env("LC_ALL", "C.UTF-8");
    command.stdin(Stdio::null());
    command
}

impl Programs for Real {
    fn output(&self, words: &[&str], ok: &[i32]) -> Option<String> {
        let output = command(words).stderr(Stdio::null()).output().ok()?;
        let is_ok = output.status.code().is_some_and(|code| ok.contains(&code));
        is_ok.then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn status(&self, words: &[&str], log: Option<&Path>) -> Result<i32> {
        let mut command = command(words);
        if let Some(log) = log {
            let file = OpenOptions::new().create(true).append(true).open(log)?;
            command.stdout(file.try_clone()?).stderr(file);
        }
        let status = match command.status() {
            // As a shell does. One program is allowed to be missing.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(127),
            status => status.with_context(|| words[0].to_owned())?,
        };
        Ok(status.code().unwrap_or(1))
    }
}

#[derive(Clone)]
pub struct Updates<P = Real> {
    pub programs: P,
    /// None: this system has none that deskd knows.
    pub manager: Option<Manager>,
    /// What can be updated here.
    pub sources: Vec<Source>,
    /// Of updates started from the menu, and copies of those of automatic ones.
    pub logs: PathBuf,
    /// The folder that notes which automatic updates were reported.
    pub state: PathBuf,
    /// Locked during an update.
    pub lock: PathBuf,
    pub helper: PathBuf,
    pub root: PathBuf,
}

impl Updates {
    pub fn new(paths: &Paths) -> Self {
        let manager = Manager::find(&paths.root, exists);
        let sources = Source::ALL.into_iter().filter(|source| match source {
            Source::System => manager.is_some(),
            Source::Flatpak => exists("flatpak"),
        });
        Self {
            programs: Real,
            manager,
            sources: sources.collect(),
            logs: paths.cache.join("updates"),
            state: paths.state.with_file_name(""),
            lock: lock_file(env::var_os("XDG_RUNTIME_DIR"), &paths.state),
            helper: "/usr/local/libexec/deskd-updates".into(),
            root: paths.root.clone(),
        }
    }
}

/// In a folder of the user's own, so that nobody else can block updates.
fn lock_file(runtime: Option<OsString>, state: &Path) -> PathBuf {
    let folder = runtime.map_or_else(|| state.to_owned(), PathBuf::from);
    folder.join("updates-menu.lock")
}

/// The `deskd` command, also for the daemon, which is another program next to it.
pub fn deskd() -> Result<String> {
    let path = env::current_exe()?.with_file_name("deskd");
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
pub mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::io::Write;

    use super::*;

    /// Answers with the first entry whose words are part of the command.
    #[derive(Default)]
    pub struct Fake {
        pub outputs: RefCell<Vec<(&'static str, String)>>,
        pub statuses: RefCell<Vec<(&'static str, i32)>>,
        /// What ran, without what was only read.
        pub ran: RefCell<Vec<String>>,
    }

    impl Fake {
        fn find<T: Clone>(entries: &RefCell<Vec<(&str, T)>>, words: &[&str]) -> Option<T> {
            let line = words.join(" ");
            let entries = entries.borrow();
            let found = entries.iter().find(|(part, _)| line.contains(part));
            found.map(|(_, value)| value.clone())
        }

        pub fn say(&self, command: &'static str, text: &str) {
            self.outputs.borrow_mut().push((command, text.to_owned()));
        }

        /// The notifications, each as its last words.
        pub fn notes(&self) -> Vec<String> {
            let ran = self.ran.borrow();
            let notes = ran.iter().filter_map(|line| {
                line.strip_prefix("notify-send -a updates -u ")
                    .or_else(|| line.split_once(" run update-click ").map(|(_, rest)| rest))
            });
            notes.map(str::to_owned).collect()
        }
    }

    impl Programs for Fake {
        fn output(&self, words: &[&str], ok: &[i32]) -> Option<String> {
            let code = Self::find(&self.statuses, words).unwrap_or(ok[0]);
            Self::find(&self.outputs, words).filter(|_| ok.contains(&code))
        }

        fn status(&self, words: &[&str], log: Option<&Path>) -> Result<i32> {
            self.ran.borrow_mut().push(words.join(" "));
            if let (Some(log), Some(text)) = (log, Self::find(&self.outputs, words)) {
                let mut file = OpenOptions::new().append(true).create(true).open(log)?;
                file.write_all(text.as_bytes())?;
            }
            Ok(Self::find(&self.statuses, words).unwrap_or(0))
        }
    }

    pub fn updates() -> (tempfile::TempDir, Updates<Fake>) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        let updates = Updates {
            programs: Fake::default(),
            manager: Some(Manager::Dnf),
            sources: Source::ALL.to_vec(),
            logs: path.join("logs"),
            state: path.join("state"),
            lock: path.join("lock"),
            helper: "/bin/true".into(),
            root: path.join("root"),
        };
        fs::create_dir(&updates.logs).unwrap();
        updates
            .programs
            .say("GetServerInformation", "ssss \"swaync\"");
        (folder, updates)
    }

    #[test]
    fn the_lock_is_never_in_a_shared_folder() {
        let folder = tempfile::tempdir().unwrap();
        let state = folder.path().join("state/deskd");
        let lock = |runtime: Option<&str>| lock_file(runtime.map(Into::into), &state);
        assert_eq!(
            lock(Some("/run/user/1")),
            Path::new("/run/user/1/updates-menu.lock")
        );
        assert_eq!(lock(None), state.join("updates-menu.lock"));
        // Its folder may not be there yet, and what is in the file stays.
        let (_folder, mut updates) = updates();
        updates.lock = lock(None);
        assert!(updates.lock().unwrap().is_some());
        fs::write(&updates.lock, "x").unwrap();
        assert!(updates.lock().unwrap().is_some());
        assert_eq!(fs::read_to_string(&updates.lock).unwrap(), "x");
    }

    #[test]
    fn a_missing_program_is_127() {
        assert_eq!(Real.status(&["/no/such"], None).unwrap(), 127);
        assert_eq!(Real.output(&["/no/such"], &[0]), None);
        assert_eq!(Real.output(&["sh", "-c", "echo x; exit 100"], &[0]), None);
        let text = Real.output(&["sh", "-c", "echo x; exit 100"], &[0, 100]);
        assert_eq!(text.as_deref(), Some("x\n"));
    }
}
