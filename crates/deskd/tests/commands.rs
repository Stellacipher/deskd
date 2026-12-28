//! Runs the program in a temporary home.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.path().join(path)).unwrap()
    }

    fn run(&self, arguments: &[&str]) -> Output {
        // Nothing of the real session, so this can't reach a running deskd or Hyprland.
        Command::new(env!("CARGO_BIN_EXE_deskd"))
            .args(arguments)
            .env_clear()
            .env("HOME", self.0.path())
            .output()
            .unwrap()
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn config_check_is_quiet_when_fine() {
    let home = Home::new();
    home.write(".config/deskd/look.toml", "[menus]\nedge = \"top\"\n");
    let output = home.run(&["config", "check"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(stdout(&output) + &stderr(&output), "");
}

#[test]
fn config_check_names_every_mistake() {
    let home = Home::new();
    home.write(".config/deskd/look.toml", "[menus]\nedge = \"left\"\n");
    home.write(".config/deskd/pointer.toml", "[mouse]\n\nscroll = 11\n");
    home.write(".config/deskd/config.toml", "[wether]\n");
    let output = home.run(&["config", "check"]);
    assert_eq!(output.status.code(), Some(1));
    let problems = stderr(&output);
    assert!(problems.contains("look.toml, line 2: "), "{problems}");
    assert!(problems.contains("pointer.toml, line 3: "), "{problems}");
    assert!(problems.contains("config.toml, line 1: "), "{problems}");
}

/// Loading GTK takes longer than everything else that opening a menu needs.
#[test]
fn the_command_does_not_load_gtk() {
    let program = fs::read(env!("CARGO_BIN_EXE_deskd")).unwrap();
    assert!(!program.windows(8).any(|text| text == b"libgtk-4"));
}

#[test]
fn opening_without_a_session_says_so() {
    let output = Home::new().run(&["open", "pointer"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("XDG_RUNTIME_DIR"),
        "{}",
        stderr(&output)
    );
}

/// The daemon, in the headless Weston of scripts/test-headless.sh.
struct Daemon {
    process: Child,
    home: Home,
}

impl Daemon {
    fn start() -> Self {
        let home = Home::new();
        home.write(".config/waybar/colors.css", "@define-color base #000;\n");
        // A battery and programs of its own: this must not act on the real computer.
        home.write("root/sys/class/power_supply/BAT0/status", "Discharging\n");
        home.write("root/sys/class/power_supply/BAT0/capacity", "15\n");
        for name in ["notify-send", "systemctl"] {
            let script = "#!/bin/sh\necho \"${0##*/} $*\" >>\"$HOME/log\"\n";
            home.write(&format!("bin/{name}"), script);
            let program = home.0.path().join("bin").join(name);
            fs::set_permissions(program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // One left behind by a crash must not be in the way.
        let socket = Path::new(&env::var_os("XDG_RUNTIME_DIR").unwrap()).join("deskd.sock");
        drop(UnixListener::bind(&socket).unwrap());
        let path = format!("{}:/usr/bin", home.0.path().join("bin").display());
        let daemon = Command::new(env!("CARGO_BIN_EXE_deskd"))
            .arg("daemon")
            .env("HOME", home.0.path())
            .env("DESKD_ROOT", home.0.path().join("root"))
            .env("PATH", path)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME")
            .spawn()
            .unwrap();
        let daemon = Self {
            process: daemon,
            home,
        };
        let start = Instant::now();
        while UnixStream::connect(&socket).is_err() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the daemon didn't start"
            );
            thread::sleep(Duration::from_millis(20));
        }
        daemon
    }

    fn ask(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_deskd"))
            .args(arguments)
            .output()
            .unwrap()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn the_daemon_answers_the_command() {
    let daemon = Daemon::start();
    // It also watches the battery.
    let start = Instant::now();
    let log = daemon.home.0.path().join("log");
    while !fs::read_to_string(&log).is_ok_and(|log| log.ends_with('\n')) {
        assert!(start.elapsed() < Duration::from_secs(5), "no warning");
        thread::sleep(Duration::from_millis(20));
    }
    let log = daemon.home.read("log");
    assert!(log.starts_with("notify-send -a battery -u normal"), "{log}");
    assert!(log.contains("15% remaining") && !log.contains("systemctl"));
    for command in ["toggle", "open"] {
        let output = daemon.ask(&[command, "pointer"]);
        assert!(output.status.success(), "{}", stderr(&output));
        let output = daemon.ask(&[command, "nope"]);
        assert_eq!(output.status.code(), Some(1));
        let problem = stderr(&output);
        assert!(
            problem.contains("nope") && problem.contains("pointer"),
            "{problem}"
        );
    }
    // Someone who connects and says nothing doesn't block the others.
    let socket = Path::new(&env::var_os("XDG_RUNTIME_DIR").unwrap()).join("deskd.sock");
    let _silent = UnixStream::connect(socket).unwrap();
    let start = Instant::now();
    assert!(daemon.ask(&["toggle", "pointer"]).status.success());
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn import_takes_the_old_settings() {
    let home = Home::new();
    home.write(".config/hypr/pointer.conf", "mouse_scroll\t3.0\n");
    assert!(home.run(&["import"]).status.success());
    assert_eq!(
        home.read(".config/deskd/pointer.toml"),
        "[mouse]\nscroll = 3.0\n"
    );
    let again = home.run(&["import"]);
    assert!(again.status.success());
    assert!(
        stdout(&again).contains("Nothing to import"),
        "{}",
        stdout(&again)
    );
}
