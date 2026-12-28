//! Notes which programs use the battery, one line of JSON for each sample.

use std::path::PathBuf;

use deskd_core::paths::Paths;

mod program;
pub mod sample;
pub mod totals;

/// Where the script kept it.
fn folder(paths: &Paths) -> PathBuf {
    paths.state.with_file_name("battery-log")
}
