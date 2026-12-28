//! The battery's files.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub(crate) const DISCHARGING: &str = "Discharging";

/// The first battery's folder.
pub(crate) fn find(root: &Path) -> Result<PathBuf> {
    let supplies = root.join("sys/class/power_supply");
    let found = fs::read_dir(&supplies).into_iter().flatten().flatten();
    found
        .filter(|supply| supply.file_name().as_encoded_bytes().starts_with(b"BAT"))
        .map(|supply| supply.path())
        .min()
        .with_context(|| format!("no battery in {}", supplies.display()))
}

/// One of its files, without the line's end.
pub(crate) fn read(battery: &Path, name: &str) -> Result<String> {
    let file = battery.join(name);
    let text = fs::read_to_string(&file).with_context(|| file.display().to_string())?;
    Ok(text.trim().to_owned())
}

pub(crate) fn number(battery: &Path, name: &str) -> Result<i64> {
    let text = read(battery, name)?;
    text.parse()
        .with_context(|| format!("{}: {text:?}", battery.join(name).display()))
}
