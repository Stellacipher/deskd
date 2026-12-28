//! Ends processes, but never one that the session needs.

use std::path::Path;

use rustix::process::{Pid, PidfdFlags, Signal, getuid, pidfd_open, pidfd_send_signal};

use crate::stats::{Process, process_file};

/// Ending any of these ends the session, or removes the bar and its menus.
const NEEDED: [&str; 7] = [
    "Hyprland",
    "start-hyprland",
    "waybar",
    "systemd",
    "(sd-pam)",
    "dbus-broker",
    "dbus-broker-lau",
];
const ENDED: &str = "already exited";

/// Whether this same process still runs, not another that got its number.
pub fn is_running(root: &Path, process: &Process) -> bool {
    let stat = process_file(root, process.pid, "stat");
    let now = stat.and_then(|stat| Process::parse(&stat));
    // A zombie has ended, and only waits for its parent to notice.
    now.is_some_and(|(now, state)| now.is_same(process) && !matches!(state, 'Z' | 'X'))
}

/// Why this process can't be ended from here.
pub fn blocker(root: &Path, process: &Process) -> Option<&'static str> {
    // Not the owner of its files, as that is root for some of the user's processes.
    let status = process_file(root, process.pid, "status");
    let owner = status.as_deref().and_then(owner);
    if owner.is_none() {
        Some(ENDED)
    } else if owner != Some(getuid().as_raw()) {
        Some("system process")
    } else if process.pid.cast_unsigned() == std::process::id()
        || NEEDED.contains(&process.name.as_str())
    {
        Some("needed by your session")
    } else {
        None
    }
}

fn owner(status: &str) -> Option<u32> {
    let ids = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    ids.split_whitespace().next()?.parse().ok()
}

/// Ask a process to end, or end it at once with `force`. Fails with the reason.
pub fn stop(root: &Path, process: &Process, force: bool) -> Result<(), String> {
    // This stays tied to one process, so once the checks below pass, the signal can't
    // reach another that got its number.
    let handle = Pid::from_raw(process.pid)
        .and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok())
        .ok_or(ENDED)?;
    if !is_running(root, process) {
        return Err(ENDED.into());
    }
    if let Some(reason) = blocker(root, process) {
        return Err(reason.into());
    }
    let signal = if force { Signal::KILL } else { Signal::TERM };
    pidfd_send_signal(handle, signal).map_err(|error| match error {
        rustix::io::Errno::SRCH => ENDED.to_owned(),
        error => error.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;
    use std::{fs, thread};

    use super::*;

    const ROOT: &str = "/";

    /// Ends with the test, also if that fails.
    struct Started(Child);

    impl Started {
        fn new(words: &[&str]) -> Self {
            let mut command = Command::new(words[0]);
            let child = command.args(&words[1..]).stdout(Stdio::piped()).spawn();
            Self(child.unwrap())
        }

        fn process(&self) -> Process {
            process(self.0.id())
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn process(pid: u32) -> Process {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        Process::parse(&stat).unwrap().0
    }

    fn end(process: &Process, force: bool) -> Result<(), String> {
        stop(Path::new(ROOT), process, force)
    }

    fn runs(process: &Process) -> bool {
        is_running(Path::new(ROOT), process)
    }

    #[test]
    fn ends_a_process() {
        let mut child = Started::new(&["sleep", "30"]);
        let process = child.process();
        assert!(runs(&process));
        assert_eq!(end(&process, false), Ok(()));
        assert_eq!(child.0.wait().unwrap().signal(), Some(15));
        assert!(!runs(&process));
        assert_eq!(end(&process, false), Err(ENDED.into()));
    }

    #[test]
    fn force_ends_one_that_ignores_the_request() {
        let script = "trap '' TERM; echo ready; while :; do sleep 0.05; done";
        let mut child = Started::new(&["sh", "-c", script]);
        let mut line = String::new();
        let output = child.0.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut line).unwrap();
        let process = child.process();
        assert_eq!(end(&process, false), Ok(()));
        thread::sleep(Duration::from_millis(200));
        assert!(runs(&process));
        assert_eq!(end(&process, true), Ok(()));
        assert_eq!(child.0.wait().unwrap().signal(), Some(9));
    }

    #[test]
    fn leaves_a_process_that_got_the_same_number() {
        let mut child = Started::new(&["sleep", "30"]);
        let old = Process {
            start: 1,
            ..child.process()
        };
        assert_eq!(end(&old, true), Err(ENDED.into()));
        assert!(child.0.try_wait().unwrap().is_none());
    }

    #[test]
    fn a_zombie_has_ended() {
        let mut child = Started::new(&["sleep", "30"]);
        let process = child.process();
        child.0.kill().unwrap();
        // Not waited for, so it stays a zombie.
        let start = std::time::Instant::now();
        while runs(&process) {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(5));
        }
        assert!(fs::exists(format!("/proc/{}", process.pid)).unwrap());
    }

    #[test]
    fn refuses_what_the_session_needs() {
        assert_eq!(end(&process(1), false), Err("system process".into()));
        let needed = Err("needed by your session".to_owned());
        assert_eq!(end(&process(std::process::id()), false), needed);
        let mut child = Started::new(&["sleep", "30"]);
        for name in NEEDED {
            let process = Process {
                name: name.into(),
                ..child.process()
            };
            assert_eq!(end(&process, false), needed);
        }
        assert!(child.0.try_wait().unwrap().is_none());
    }
}
