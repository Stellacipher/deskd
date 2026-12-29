//! Tries a change, and undoes it unless the user says to keep it.
//!
//! This is a process of its own, so that the old settings come back even if the menu is
//! closed, crashes or can't be seen.

use std::fs::File;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{env, thread};

use anyhow::{Context, Result};
use deskd_core::command::run as run_program;
use deskd_core::hypr::{EvalError, Hypr};
use deskd_core::paths::Paths;
use deskd_core::text::clean;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};

use crate::monitor::{self, State};
use crate::rule::lua;
use crate::store::Store;

/// How long the user has to answer.
pub const CONFIRM_TIME: Duration = Duration::from_secs(15);
const APPLY_TIME: Duration = Duration::from_secs(3);

/// What the menu writes to keep the change. Anything else undoes it.
pub const KEEP: &str = "keep";
/// What the menu gets to read: one of these, and a tab before any details.
pub const APPLIED: &str = "applied";
pub const PROBLEM: &str = "problem";
/// It was kept, and saving it worked or failed.
pub const SAVED: &str = "saved";
pub const UNSAVED: &str = "unsaved";
pub const DONE: &str = "done";

#[derive(Deserialize, Serialize)]
pub struct Trial {
    /// The display's port, and its name in rules.
    pub name: String,
    pub key: String,
    pub old: State,
    pub new: State,
    pub then: Then,
}

/// What to do with a change that is kept.
#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub enum Then {
    Save,
    /// Remove the display's rule.
    Forget,
    /// Nothing, as for a display that is off: it would stay dark after a restart.
    LeaveIt,
}

impl Trial {
    /// The command that runs it. It gets a scope of its own, as systemd would otherwise
    /// end it together with deskd.
    pub fn command(&self) -> Result<Vec<String>> {
        let deskd: PathBuf = env::current_exe()?.with_file_name("deskd");
        let mut words: Vec<String> = ["systemd-run", "--user", "--scope", "--collect", "--quiet"]
            .map(str::to_owned)
            .into();
        words.extend([
            deskd.to_string_lossy().into_owned(),
            "run".into(),
            "display-trial".into(),
            serde_json::to_string(self)?,
        ]);
        Ok(words)
    }
}

/// `trial` is a `Trial` in JSON.
pub fn run(paths: &Paths, trial: &str) -> Result<()> {
    let trial: Trial = serde_json::from_str(trial)?;
    let hypr = Hypr::from_env().context("Hyprland isn't running")?;
    let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?);
    let lock = File::create(runtime.join("display-change.lock"))?;
    // An earlier change may still be undone.
    flock(&lock, FlockOperation::LockExclusive)?;

    let is_kept = match apply(&hypr, &trial, &trial.new) {
        Ok(()) => confirm(),
        Err(problem) => {
            say(PROBLEM, &problem);
            false
        }
    };
    if is_kept {
        let store = Store::new(paths.clone(), Some(hypr));
        let saved = match trial.then {
            Then::Save => store.save(&trial.key, Some(&trial.new.rule)),
            Then::Forget => store.save(&trial.key, None),
            Then::LeaveIt => Ok(()),
        };
        match saved {
            Ok(()) => say(SAVED, ""),
            Err(error) => {
                let problem = format!("{error:#}");
                say(UNSAVED, &problem);
                notify("Display settings not saved", &problem);
            }
        }
    } else if let Err(problem) = apply(&hypr, &trial, &trial.old) {
        notify("Could not restore the display", &problem);
    }
    say(DONE, "");
    Ok(())
}

/// Apply a state and wait until the display has it.
fn apply(hypr: &Hypr, trial: &Trial, state: &State) -> Result<(), String> {
    let result = hypr.eval(&lua(&trial.key, &state.rule, state.off));
    result.map_err(|error| match error {
        EvalError::Rejected(_) => "Hyprland rejected the settings".to_owned(),
        error => error.to_string(),
    })?;
    let start = Instant::now();
    loop {
        let problem = match monitor::all(hypr) {
            Ok(all) => match all.iter().find(|monitor| monitor.name == trial.name) {
                Some(monitor) => monitor.mismatch(&all, state),
                None => Some("The display is no longer connected".to_owned()),
            },
            Err(error) => Some(format!("Hyprland did not list the displays: {error}")),
        };
        match problem {
            None => return Ok(()),
            Some(problem) if start.elapsed() >= APPLY_TIME => return Err(problem),
            Some(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Wait for the menu's answer. Silence, or a menu that is gone, means no.
fn confirm() -> bool {
    say(APPLIED, "");
    let input = io::stdin();
    let time = CONFIRM_TIME.try_into().expect("a short time");
    let is_ready = poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&time));
    let mut answer = String::new();
    is_ready.is_ok_and(|count| count > 0)
        && input.lock().read_line(&mut answer).is_ok()
        && answer.trim() == KEEP
}

/// Tell the menu, which may be gone.
fn say(what: &str, details: &str) {
    let mut output = io::stdout();
    let _ = writeln!(output, "{what}\t{}", clean(details)).and_then(|()| output.flush());
}

fn notify(title: &str, text: &str) {
    if let Err(error) = run_program(&["notify-send", "-a", "display", title, text]) {
        eprintln!("{title}: {text} ({error:#})");
    }
}
