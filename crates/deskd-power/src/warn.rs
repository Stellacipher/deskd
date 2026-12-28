//! Warns about a low battery, and suspends before it is empty.

use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, thread};

use anyhow::{Context, Result};
use deskd_core::command::run;
use deskd_core::paths::Paths;

use crate::battery;

/// Each acts once until the battery charges again.
const LEVELS: [u32; 5] = [20, 15, 10, 5, SUSPEND];
const SUSPEND: u32 = 2;
/// The time to plug in after the last warning.
const GRACE: Duration = Duration::from_secs(10);

const PERIOD: Duration = Duration::from_secs(60);

/// Check the battery every minute, as long as there is one. This needs a thread of its own,
/// so that a menu that hangs can't stop the suspend.
pub fn watch(paths: &Paths) {
    let mut last = String::new();
    loop {
        // One can be put in later.
        let result = battery::find(&paths.root).map_or(Ok(()), |_| run_once(paths, false));
        let problem = result.map_or_else(|error| format!("{error:#}"), |()| String::new());
        if problem != last && !problem.is_empty() {
            eprintln!("battery warnings: {problem}");
        }
        last = problem;
        thread::sleep(PERIOD);
    }
}

/// Check the battery once. With `dry_run` it only says what
/// it would do.
pub fn run_once(paths: &Paths, dry_run: bool) -> Result<()> {
    let folder = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    let folder = PathBuf::from(folder);
    if dry_run {
        check(
            &paths.root,
            &folder.join("battery-warn-dry-run.state"),
            &DryRun,
        )
    } else {
        // The script's file, so that changing over doesn't repeat a warning.
        check(&paths.root, &folder.join("battery-notify.state"), &Desktop)
    }
}

trait Actions {
    fn notify(&self, urgency: &str, title: &str, text: &str) -> Result<()>;
    fn wait(&self);
    fn suspend(&self) -> Result<()>;
}

struct Desktop;

impl Actions for Desktop {
    fn notify(&self, urgency: &str, title: &str, text: &str) -> Result<()> {
        let replace = "string:x-canonical-private-synchronous:battery";
        run(&[
            "notify-send",
            "-a",
            "battery",
            "-u",
            urgency,
            "-h",
            replace,
            title,
            text,
        ])
    }

    fn wait(&self) {
        thread::sleep(GRACE);
    }

    fn suspend(&self) -> Result<()> {
        run(&["systemctl", "suspend"])
    }
}

struct DryRun;

impl Actions for DryRun {
    fn notify(&self, urgency: &str, title: &str, text: &str) -> Result<()> {
        println!("would notify ({urgency}): {title}: {text}");
        Ok(())
    }

    fn wait(&self) {}

    fn suspend(&self) -> Result<()> {
        println!("would suspend");
        Ok(())
    }
}

fn check(root: &Path, state: &Path, actions: &dyn Actions) -> Result<()> {
    let battery = battery::find(root)?;
    if battery::read(&battery, "status")? != battery::DISCHARGING {
        forget(state);
        return Ok(());
    }
    let capacity = battery::number(&battery, "capacity")?;
    let Some(level) = LEVELS
        .into_iter()
        .filter(|level| capacity <= i64::from(*level))
        .min()
    else {
        return Ok(());
    };
    if last_level(state).is_some_and(|last| level >= last) {
        return Ok(());
    }
    let (urgency, title, text) = match level {
        SUSPEND => (
            "critical",
            "Battery critically low",
            format!("{capacity}% — suspending shortly."),
        ),
        5 | 10 => (
            "critical",
            "Battery critical",
            format!("{capacity}% remaining — plug in now."),
        ),
        _ => (
            "normal",
            "Battery low",
            format!("{capacity}% remaining — consider plugging in."),
        ),
    };
    // Neither a missing notification nor a full disk may stop the suspend.
    let warned = actions.notify(urgency, title, &text);
    if level > SUSPEND {
        // Not noted if it fails, such as before the notifications have started.
        warned.context("couldn't warn")?;
    } else if let Err(error) = warned {
        eprintln!("deskd: couldn't warn about the battery: {error:#}");
    }
    // Before the wait, so that waking up from another suspend doesn't cause this one.
    if let Err(error) = fs::write(state, format!("{level}\n")) {
        eprintln!("deskd: {}: {error}", state.display());
    }
    if level > SUSPEND {
        return Ok(());
    }
    actions.wait();
    if battery::read(&battery, "status").is_ok_and(|status| status != battery::DISCHARGING) {
        forget(state);
        return Ok(());
    }
    actions
        .suspend()
        .inspect_err(|_| forget(state))
        .context("couldn't suspend; trying again on the next run")
}

/// The level that acted last.
fn last_level(state: &Path) -> Option<u32> {
    fs::read_to_string(state).ok()?.trim().parse().ok()
}

fn forget(state: &Path) {
    let _ = fs::remove_file(state);
}

#[cfg(test)]
mod tests;
