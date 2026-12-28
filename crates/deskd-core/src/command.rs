//! Running other programs.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::{env, fs};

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

/// Whether a program is installed. It can also be given by its whole path.
pub fn exists(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|folders| is_in(&folders, program))
}

fn is_in(folders: &OsStr, program: &str) -> bool {
    !program.is_empty()
        && env::split_paths(folders).any(|folder| {
            fs::metadata(folder.join(program))
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        })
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

#[cfg(test)]
mod tests {
    use std::fs::Permissions;

    use super::*;

    #[test]
    fn finds_programs_in_the_path() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for name in ["there", "plain"] {
            fs::write(path(name), "").unwrap();
        }
        fs::set_permissions(path("there"), Permissions::from_mode(0o755)).unwrap();
        fs::create_dir(path("folder")).unwrap();
        let folders = env::join_paths(["/nonexistent".into(), folder.path().to_owned()]).unwrap();
        let found = |name: &str| is_in(&folders, name);
        assert!(found("there") && found(&path("there").to_string_lossy()));
        for name in ["plain", "folder", "missing", ""] {
            assert!(!found(name), "{name}");
        }
        assert!(exists("sh"));
    }
}
