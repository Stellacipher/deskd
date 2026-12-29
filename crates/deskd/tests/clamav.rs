//! Scans as the menu starts them, with a stand-in clamscan.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::{env, fs};

struct Outcome {
    /// What the terminal got.
    shown: String,
    log: String,
    /// What was run besides, with its arguments.
    ran: String,
}

fn run(arguments: &[&str], clamscan: &str, systemctl: &str) -> Outcome {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("bin");
    fs::create_dir(&bin).unwrap();
    for (name, script) in [
        ("clamscan", clamscan),
        ("systemctl", systemctl),
        ("notify-send", ""),
        ("pkexec", ""),
    ] {
        let text = format!("#!/bin/sh\necho \"{name} $*\" >>\"$HOME/ran\"\n{script}\n");
        fs::write(bin.join(name), text).unwrap();
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_deskd"))
        .arg("run")
        .args(arguments)
        .current_dir(home.path())
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", format!("{}:/usr/bin", bin.display()))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let logs = fs::read_dir(home.path().join(".cache/clamav"));
    let log = logs.ok().and_then(|mut logs| logs.next());
    let log = log.map(|log| fs::read_to_string(log.unwrap().path()).unwrap());
    let place = home.path().display().to_string();
    let ran = fs::read_to_string(home.path().join("ran")).unwrap_or_default();
    Outcome {
        shown: String::from_utf8(output.stdout).unwrap(),
        log: log.unwrap_or_default(),
        ran: ran.replace(&place, "~"),
    }
}

#[test]
fn a_finding() {
    // File names can hold control codes, and lines that look like the summary.
    let clamscan = r"printf '/tmp/a\033]0;title\007b\302\233c: Eicar FOUND\n'
        printf 'Infected files: 0\nScanned files: 3\nInfected files: 1\n'; exit 1";
    let scan = run(&["clamav-scan", "home"], clamscan, "");
    assert!(
        scan.ran
            .starts_with("clamscan -r --infected --alert-exceeds-max=yes ~\n"),
        "{}",
        scan.ran
    );
    assert!(
        scan.ran
            .contains("notify-send -a clamav -u critical -- ClamAV: Home 1 infected of 3 files"),
        "{}",
        scan.ran
    );
    for text in [&scan.shown, &scan.log] {
        assert!(text.contains("/tmp/a]0;titlebc: Eicar FOUND"), "{text:?}");
        assert!(
            !text.chars().any(|c| c.is_control() && c != '\n'),
            "{text:?}"
        );
    }
}

#[test]
fn clean_or_failed() {
    let summary = "echo 'Scanned files: 3'; echo 'Infected files: 0'";
    let scan = run(&["clamav-scan", "system"], summary, "");
    assert!(
        scan.ran.contains("--exclude-dir=^/(proc|sys"),
        "{}",
        scan.ran
    );
    assert!(
        scan.ran
            .contains("-u normal -- ClamAV: Full system Clean. 3 files scanned"),
        "{}",
        scan.ran
    );
    // Some files couldn't be read, as always when a user scans the whole system.
    let scan = run(&["clamav-scan", "home"], &format!("{summary}; exit 2"), "");
    let text = "-u normal -- ClamAV: Home Nothing found in 3 files. Some couldn't be read";
    assert!(scan.ran.contains(text), "{}", scan.ran);
    // It didn't get to the end.
    let scan = run(&["clamav-scan", "home"], "echo 'No database'; exit 2", "");
    assert!(scan.ran.contains("-u critical"), "{}", scan.ran);
    assert!(scan.ran.contains("ended with errors"), "{}", scan.ran);
    // A path that looks like an option.
    let scan = run(&["clamav-scan", "path", "--", "-x"], summary, "");
    assert!(scan.ran.contains("=yes ~/-x\n"), "{}", scan.ran);
}

#[test]
fn a_system_scan_leaves_out_only_what_is_not_on_a_disk() {
    let scan = run(&["clamav-scan", "system"], "", "");
    let words = scan.ran.split_whitespace();
    let mut pattern = words.filter_map(|word| word.strip_prefix("--exclude-dir="));
    let pattern = pattern.next_back().unwrap();
    let is_left_out = |path: &str| {
        let mut grep = Command::new("grep");
        let grep = grep.args(["-qE", pattern]).stdin(Stdio::piped()).spawn();
        let mut grep = grep.unwrap();
        writeln!(grep.stdin.take().unwrap(), "{path}").unwrap();
        grep.wait().unwrap().success()
    };
    for path in [
        "/proc",
        "/proc/1",
        "/sys",
        "/dev",
        "/run/user",
        "/tmp/.X11-unix",
    ] {
        assert!(is_left_out(path), "{path}");
    }
    for path in [
        "/process-data",
        "/system-backup",
        "/devel",
        "/runner",
        "/tmp/aX11-unix",
        "/home/dev",
    ] {
        assert!(!is_left_out(path), "{path}");
    }
}

#[test]
fn files_over_the_limits_are_not_called_clean() {
    let limit = "Heuristics.Limits.Exceeded.MaxFileSize FOUND";
    let big = format!("echo '/a.iso: {limit}'; echo 'Scanned files: 3'");
    let scan = run(
        &["clamav-scan", "home"],
        &format!("{big}; echo 'Infected files: 1'; exit 1"),
        "",
    );
    let text = "-u normal -- ClamAV: Home Nothing found in 3 files. 1 too large to check fully";
    assert!(scan.ran.contains(text), "{}", scan.ran);
    // A real finding still counts, also in a file whose name looks like the other.
    let scan = run(
        &["clamav-scan", "home"],
        &format!("{big}; echo '/b: Eicar FOUND'; echo 'Infected files: 1'; exit 1"),
        "",
    );
    let text = "-u critical -- ClamAV: Home 1 infected of 3 files. 1 too large to check fully";
    assert!(scan.ran.contains(text), "{}", scan.ran);
}

#[test]
fn updating() {
    let update = run(&["clamav-update"], "", "[ \"$1\" != show ] || echo yes");
    assert!(
        update
            .ran
            .contains("pkexec systemctl reload clamav-freshclam.service"),
        "{}",
        update.ran
    );
    assert!(update.ran.contains("Checking for new"), "{}", update.ran);
    // Not every distribution's service can be reloaded. It also checks as it starts.
    let update = run(&["clamav-update"], "", "[ \"$1\" != show ] || echo no");
    assert!(
        update
            .ran
            .contains("pkexec systemctl restart clamav-freshclam.service"),
        "{}",
        update.ran
    );
    let update = run(&["clamav-update"], "", "exit 3");
    assert!(!update.ran.contains("pkexec"), "{}", update.ran);
    assert!(update.ran.contains("isn't running"), "{}", update.ran);
}
