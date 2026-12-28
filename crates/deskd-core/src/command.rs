//! Running other programs.

use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

fn command(words: &[&str]) -> Command {
    let mut command = Command::new(words[0]);
    // Their output gets read here, so it must not be translated.
    command
        .args(&words[1..])
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null());
    command
}

/// Run a program and wait for it.
pub fn run(words: &[&str]) -> Result<()> {
    let status = command(words)
        .stdout(Stdio::null())
        .status()
        .with_context(|| words[0].to_owned())?;
    if !status.success() {
        bail!("{} failed", words[0]);
    }
    Ok(())
}

/// Run a program and return what it printed.
pub fn output(words: &[&str]) -> Result<String> {
    let output = command(words)
        .stderr(Stdio::null())
        .output()
        .with_context(|| words[0].to_owned())?;
    if !output.status.success() {
        bail!("{} failed", words[0]);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Show a short notification that replaces the last one with the same id, with a
/// bar if there is a percentage.
pub fn osd(app: &str, id: &str, title: &str, text: &str, percent: Option<u32>) -> Result<()> {
    let replace = format!("string:x-canonical-private-synchronous:{id}");
    let value = percent.map(|percent| format!("int:value:{percent}"));
    let mut words = vec!["notify-send", "-a", app, "-t", "1500", "-h", &replace];
    if let Some(value) = &value {
        words.extend(["-h", value]);
    }
    words.extend([title, text]);
    run(&words)
}
