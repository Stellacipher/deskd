//! Scans and the update of the virus database. Programs of their own do this, so that
//! they go on without the menu.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};
use deskd_core::paths::Paths;
use jiff::ZonedDateTime;

/// The service that updates the virus database. Distributions name it differently.
const SERVICES: [&str; 2] = ["clamav-freshclam.service", "freshclam.service"];
/// What a scan of everything leaves out, as it isn't on a disk.
const NOT_FILES: &str = r"--exclude-dir=^/(proc|sys|dev|run|tmp/\.X11-unix)(/|$)";
/// Has clamscan name the files that it didn't check to their end, as if they were infected.
const NAME_LIMITED: &str = "--alert-exceeds-max=yes";
const LIMITED: &str = "Heuristics.Limits.Exceeded";

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Home,
    System,
    Path(PathBuf),
}

impl Target {
    fn name(&self) -> String {
        match self {
            Self::Home => "Home".into(),
            Self::System => "Full system".into(),
            Self::Path(path) => plain(&path.to_string_lossy()),
        }
    }
}

pub(crate) fn logs(paths: &Paths) -> PathBuf {
    paths.cache.join("clamav")
}

pub(crate) fn last_log(paths: &Paths) -> Option<PathBuf> {
    let files = fs::read_dir(logs(paths)).ok()?.flatten();
    let is_log = |name: &str| name.starts_with("scan-") && name.ends_with(".log");
    let names = files.filter_map(|file| file.file_name().into_string().ok());
    // Their names have the time.
    let last = names.filter(|name| is_log(name)).max()?;
    Some(logs(paths).join(last))
}

/// Without control characters, which file names can have and would drive the terminal.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// Scan in this terminal, and keep it open until Enter.
pub fn scan(paths: &Paths, target: &Target) -> Result<()> {
    let time = ZonedDateTime::now();
    fs::create_dir_all(logs(paths))?;
    let name = time.strftime("scan-%Y%m%d-%H%M%S.log").to_string();
    let path = logs(paths).join(name);
    let mut log = File::create(&path).with_context(|| path.display().to_string())?;

    let name = target.name();
    let line = "-".repeat(40);
    println!("ClamAV scan: {name}\nLog: {}", path.display());
    println!("Started: {}\n{line}", time.strftime("%Y-%m-%d %H:%M"));
    let result = run(paths, target, &mut log);
    println!("{line}");
    let (text, is_bad) = match result {
        Ok((code, Some(counts))) => counts.describe(code),
        Ok((_, None)) => ("The scan ended with errors".into(), true),
        Err(error) => (format!("Couldn't scan: {error:#}"), true),
    };
    println!("{text}");
    notify(&format!("ClamAV: {name}"), &text, is_bad);
    print!("\nPress Enter to close…");
    io::stdout().flush()?;
    io::stdin().read_line(&mut String::new())?;
    Ok(())
}

/// Scan, and return how clamscan ended and what it counted, if it got that far.
fn run(paths: &Paths, target: &Target, log: &mut File) -> Result<(Option<i32>, Option<Counts>)> {
    let mut command = Command::new("clamscan");
    command.args(["-r", "--infected", NAME_LIMITED]);
    match target {
        Target::Home => command.arg(&paths.home),
        Target::System => command.args([NOT_FILES, "/"]),
        // An absolute path can't be mistaken for an option.
        Target::Path(path) => command.arg(std::path::absolute(path)?),
    };
    let (reader, writer) = io::pipe()?;
    command.stdin(Stdio::null());
    command.stdout(writer.try_clone()?).stderr(writer);
    let mut process = command.spawn().context("clamscan")?;
    drop(command); // it has the other ends of the pipe

    let mut lines = Vec::new();
    for line in BufReader::new(reader).split(b'\n') {
        let line = plain(&String::from_utf8_lossy(&line?));
        println!("{line}");
        writeln!(log, "{line}")?;
        lines.push(line);
    }
    Ok((process.wait()?.code(), Counts::of(&lines)))
}

#[derive(Debug, PartialEq)]
struct Counts {
    infected: u64,
    scanned: u64,
    /// Larger than clamscan's limits, so only checked in part.
    limited: u64,
}

impl Counts {
    /// What to tell, and whether it is bad.
    fn describe(&self, code: Option<i32>) -> (String, bool) {
        let Self {
            infected,
            scanned,
            limited,
        } = self;
        let mut text = match (infected, limited, code) {
            (0, 0, Some(0)) => format!("Clean. {scanned} files scanned"),
            (0, _, Some(0 | 1)) => format!("Nothing found in {scanned} files"),
            (0, _, _) => format!("Nothing found in {scanned} files. Some couldn't be read"),
            _ => format!("{infected} infected of {scanned} files"),
        };
        if *limited > 0 {
            text += &format!(". {limited} too large to check fully");
        }
        (text, *infected > 0)
    }

    /// The last ones count: a file's name could look like an earlier one.
    fn of(lines: &[String]) -> Option<Self> {
        let count = |name: &str| {
            let mut lines = lines.iter().rev();
            let number = lines.find_map(|line| line.strip_prefix(name))?;
            number.trim().parse().ok()
        };
        let found = lines.iter().filter_map(|line| line.strip_suffix(" FOUND"));
        let is_limited = |line: &&str| {
            let name = line.rsplit(": ").next();
            name.is_some_and(|name| name.starts_with(LIMITED))
        };
        let (limited, others): (Vec<&str>, Vec<&str>) = found.partition(is_limited);
        let infected: u64 = count("Infected files:")?;
        let limited = limited.len() as u64;
        Some(Self {
            // A file's name can have lines that look like limited ones, which must not hide
            // what was found.
            infected: infected.saturating_sub(limited).max(others.len() as u64),
            scanned: count("Scanned files:")?,
            limited,
        })
    }
}

fn service(exists: impl Fn(&str) -> bool) -> &'static str {
    let found = SERVICES.into_iter().find(|service| exists(service));
    found.unwrap_or(SERVICES[0])
}

/// Have the virus database checked for updates now.
pub fn update() -> Result<()> {
    let status = |words: &[&str]| {
        let mut command = Command::new(words[0]);
        command.args(&words[1..]).status().map(|s| s.success())
    };
    let service = service(|name| {
        let mut command = Command::new("systemctl");
        command.args(["cat", name]);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        command.status().is_ok_and(|status| status.success())
    });
    if !status(&["systemctl", "is-active", "--quiet", service])? {
        let text = format!(
            "{service} isn't running. Turn it on with: sudo systemctl enable --now {service}"
        );
        notify("ClamAV", &text, true);
    } else if status(&["pkexec", "systemctl", again(service), service])? {
        notify("ClamAV", "Checking for new virus definitions", false);
    } else {
        notify("ClamAV", "Couldn't update the virus definitions", true);
    }
    Ok(())
}

/// How to have the service check now. It also does as it starts, and not every
/// distribution's can be reloaded.
fn again(service: &str) -> &'static str {
    let words = ["show", "--property=CanReload", "--value", service];
    let answer = Command::new("systemctl").args(words).output();
    if answer.is_ok_and(|answer| answer.stdout.trim_ascii() == b"yes") {
        "reload"
    } else {
        "restart"
    }
}

fn notify(title: &str, text: &str, is_bad: bool) {
    let urgency = if is_bad { "critical" } else { "normal" };
    let words = ["-a", "clamav", "-u", urgency, "--", title, text];
    if let Err(error) = Command::new("notify-send").args(words).status() {
        eprintln!("notify-send: {error}");
    }
}

/// What someone typed as a path, with ~ for the home folder.
pub(crate) fn typed_path(home: &Path, text: &str) -> PathBuf {
    let text = text.trim();
    match text.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => home.join(text), // which an absolute path replaces
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_update_service() {
        let only = |name: &'static str| service(move |service| service == name);
        assert_eq!(only("freshclam.service"), "freshclam.service"); // openSUSE
        assert_eq!(only("clamav-freshclam.service"), "clamav-freshclam.service");
        assert_eq!(service(|_| true), "clamav-freshclam.service");
        assert_eq!(service(|_| false), "clamav-freshclam.service");
    }

    #[test]
    fn counts() {
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        let text = "Infected files: 0\n/tmp/a: Eicar FOUND\nScanned files: 31\nInfected files: 2";
        let expected = Counts {
            infected: 2,
            scanned: 31,
            limited: 0,
        };
        assert_eq!(Counts::of(&lines(text)), Some(expected));
        assert_eq!(Counts::of(&[]), None);
    }

    #[test]
    fn typed_paths() {
        let home = Path::new("/home/me");
        for (text, path) in [
            (" ~ ", "/home/me"),
            ("~/a b", "/home/me/a b"),
            ("/tmp", "/tmp"),
            ("Downloads", "/home/me/Downloads"),
            ("~other", "/home/me/~other"),
        ] {
            assert_eq!(typed_path(home, text), Path::new(path));
        }
    }
}
