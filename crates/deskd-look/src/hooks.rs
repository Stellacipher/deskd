//! Runs the user's own scripts, with which other apps follow the theme.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use anyhow::{Context, Result, bail};
use rustix::process::{Pid, Signal, kill_process_group};

/// How long each script may take.
pub(crate) const LIMIT: Duration = Duration::from_secs(10);
/// How the variables with a theme's `extra` start.
pub(crate) const EXTRA: &str = "DESKD_EXTRA_";

/// Run the programs in a folder, one at a time in order of name. All of them run, even if
/// some fail; the error names those. They can run more than once for the same theme.
/// `is_wanted` is asked before each, and ends it early.
pub(crate) fn run(
    folder: &Path,
    variables: &[(String, String)],
    limit: Duration,
    is_wanted: impl Fn() -> bool,
) -> Result<()> {
    let mut failed = Vec::new();
    for file in programs(folder).with_context(|| folder.display().to_string())? {
        if !is_wanted() {
            break;
        }
        let problem = match run_one(&file, variables, limit) {
            Ok(Some(status)) if status.success() => continue,
            Ok(Some(status)) => status.to_string(),
            Ok(None) => format!("took over {} s", limit.as_secs_f32()),
            Err(error) => error.to_string(),
        };
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        failed.push(format!("{name} ({problem})"));
    }
    if !failed.is_empty() {
        bail!("hooks failed: {}", failed.join(", "));
    }
    Ok(())
}

fn programs(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let is_hidden = entry.file_name().as_encoded_bytes().starts_with(b".");
        // This follows links, which may lead into a dotfiles repo.
        let is_program = fs::metadata(entry.path())
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0);
        if is_program && !is_hidden {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

/// Returns nothing if it took too long.
fn run_one(
    file: &Path,
    variables: &[(String, String)],
    limit: Duration,
) -> io::Result<Option<ExitStatus>> {
    // If deskd ends first, as with Ctrl+C, the kernel tells `timeout`, which ends the hook
    // and what it started.
    let mut command = Command::new("setpriv");
    command.args(["--pdeathsig", "TERM", "--", "timeout", "--kill-after=1"]);
    command.arg((limit + Duration::from_secs(5)).as_secs_f32().to_string());
    command.arg(file);
    // What it prints as an error goes to the journal, or the terminal.
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command.process_group(0); // to end it with what it started
    for (name, _) in env::vars_os() {
        if name.as_encoded_bytes().starts_with(EXTRA.as_bytes()) {
            command.env_remove(name);
        }
    }
    command.envs(variables.iter().map(|(name, value)| (name, value)));
    let mut child = command.spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if start.elapsed() >= limit {
            end(&mut child)?;
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn end(child: &mut Child) -> io::Result<()> {
    // It hasn't been waited for, so the number is still its own.
    if let Some(group) = Pid::from_raw(child.id().cast_signed()) {
        let _ = kill_process_group(group, Signal::KILL);
    }
    child.wait().map(|_| ())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// One test at a time: a program that another starts while a script is being written
    /// would hold that script open, and then it can't run.
    pub(crate) static ALONE: Mutex<()> = Mutex::new(());
    type Home = (tempfile::TempDir, MutexGuard<'static, ()>);

    /// A folder for hooks, and one next to it for what they write.
    fn folders() -> (Home, PathBuf, PathBuf) {
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let home = tempfile::tempdir().unwrap();
        let (hooks, out) = (home.path().join("hooks"), home.path().join("out"));
        fs::create_dir(&hooks).unwrap();
        fs::create_dir(&out).unwrap();
        ((home, alone), hooks, out)
    }

    fn write(folder: &Path, name: &str, text: &str, mode: u32) {
        let file = folder.join(name);
        fs::write(&file, text).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
    }

    pub(crate) fn hook(folder: &Path, name: &str, commands: &str) {
        write(folder, name, &format!("#!/bin/sh\n{commands}\n"), 0o755);
    }

    fn variables(out: &Path) -> Vec<(String, String)> {
        vec![
            ("DESKD_THEME".into(), "nord".into()),
            ("OUT".into(), out.to_str().unwrap().into()),
        ]
    }

    fn ended(pid: &str) -> bool {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat.contains(") Z "),
            Err(_) => true,
        }
    }

    #[test]
    fn hooks_run_in_order_with_their_variables() {
        let (_home, hooks, out) = folders();
        for name in ["b", "a", ".d"] {
            let commands = format!("echo {name} $DESKD_THEME >>\"$OUT/log\"");
            hook(&hooks, name, &commands);
        }
        write(&hooks, "c", "#!/bin/sh\necho c >>\"$OUT/log\"\n", 0o644);
        run(&hooks, &variables(&out), LIMIT, || true).unwrap();
        let log = fs::read_to_string(out.join("log")).unwrap();
        assert_eq!(log, "a nord\nb nord\n");
    }

    #[test]
    fn no_folder_means_no_hooks() {
        let (home, _hooks, out) = folders();
        run(&home.0.path().join("none"), &variables(&out), LIMIT, || {
            true
        })
        .unwrap();
    }

    #[test]
    fn a_failure_is_named_and_the_rest_run() {
        let (_home, hooks, out) = folders();
        hook(&hooks, "a", "exit 3");
        write(&hooks, "b", "not a program", 0o755);
        hook(&hooks, "c", "echo >\"$OUT/c\"");
        let problem = run(&hooks, &variables(&out), LIMIT, || true).unwrap_err();
        let problem = problem.to_string();
        assert!(problem.contains("a (exit status: 3), b ("), "{problem}");
        assert!(!problem.contains("c ("), "{problem}");
        assert!(out.join("c").exists());
    }

    #[test]
    fn a_hook_that_hangs_ends_with_its_children() {
        let (_home, hooks, out) = folders();
        hook(&hooks, "slow", "sleep 60 &\necho $! >\"$OUT/pid\"\nwait");
        let start = Instant::now();
        let problem = run(&hooks, &variables(&out), Duration::from_millis(300), || {
            true
        })
        .unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(problem.to_string().contains("slow (took over"), "{problem}");
        let pid = fs::read_to_string(out.join("pid")).unwrap();
        while !ended(pid.trim()) {
            assert!(start.elapsed() < Duration::from_secs(5), "the child runs");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn what_a_hook_leaves_running_is_not_waited_for() {
        let (_home, hooks, out) = folders();
        hook(&hooks, "a", "sleep 3 &");
        let start = Instant::now();
        run(&hooks, &variables(&out), LIMIT, || true).unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
