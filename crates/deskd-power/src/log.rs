//! Notes which programs use the battery, one line of JSON for each sample.

use std::path::PathBuf;

use anyhow::Result;
use deskd_core::command::run;
use deskd_core::paths::Paths;

mod program;
pub mod sample;
pub mod totals;

/// Each month has a file of its own.
const MONTH: &str = "%Y-%m.jsonl";

/// Samples every minute. Off until someone switches it on in the battery usage menu.
const TIMER: &str = "battery-log.timer";

pub fn is_recording() -> bool {
    run(&["systemctl", "--user", "is-enabled", "--quiet", TIMER]).is_ok()
}

pub fn set_recording(on: bool) -> Result<()> {
    let action = if on { "enable" } else { "disable" };
    run(&["systemctl", "--user", action, "--now", TIMER])
}

fn folder(paths: &Paths) -> PathBuf {
    paths.state.with_file_name("battery-log")
}
