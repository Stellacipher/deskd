//! Runs the bar fields and keys as Waybar and Hyprland do, with stand-in programs.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use std::{fs, thread};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        fs::create_dir_all(home.path("run")).unwrap();
        fs::create_dir_all(home.path("bin")).unwrap();
        home
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap_or_default()
    }

    /// A stand-in program that notes its arguments in `log`, then runs a script.
    fn program(&self, name: &str, script: &str) {
        let path = self.path("bin").join(name);
        let log = self.path("log");
        let text = format!(
            "#!/bin/sh\necho \"{name} $*\" >>{}\n{script}\n",
            log.display()
        );
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_deskd"));
        command
            .args(arguments)
            .env_clear()
            .env("HOME", self.0.path())
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("PATH", format!("{}:/usr/bin", self.path("bin").display()));
        command
    }

    fn run(&self, arguments: &[&str]) -> String {
        let output = self.command(arguments).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn field(&self, name: &str) -> Field {
        let mut process = self
            .command(&["bar", name])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = process.stdout.take().unwrap();
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Field { process, lines }
    }
}

struct Field {
    process: Child,
    lines: Receiver<String>,
}

impl Field {
    fn next(&self) -> serde_json::Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(5))
            .expect("no new line");
        serde_json::from_str(&line).unwrap()
    }

    fn is_quiet(&self) -> bool {
        self.lines.recv_timeout(Duration::from_millis(300)).is_err()
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "waited too long for {what}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn is_running(pid: &str) -> bool {
    // A process that ended but wasn't collected yet still has a folder.
    fs::read_to_string(Path::new("/proc").join(pid.trim()).join("stat"))
        .is_ok_and(|stat| !stat.contains(") Z "))
}

#[test]
fn the_clock_shows_the_time_and_its_popup() {
    let home = Home::new();
    let clock = home.field("clock");
    let first = clock.next();
    let date = Command::new("date")
        .env("LC_ALL", "C")
        .arg("+%H:%M · %a %b %d")
        .output()
        .unwrap();
    assert_eq!(
        first["text"],
        String::from_utf8(date.stdout).unwrap().trim()
    );
    assert_eq!(first["class"], serde_json::json!([]));
    let marker = home.path(".local/state/deskd/calendar-open");
    fs::write(&marker, "").unwrap();
    assert_eq!(clock.next()["class"], serde_json::json!(["active"]));
    fs::remove_file(&marker).unwrap();
    assert_eq!(clock.next()["class"], serde_json::json!([]));
}

#[test]
fn a_field_ends_with_its_reader_and_takes_its_helper_along() {
    let home = Home::new();
    let pid = home.path("pid");
    home.program(
        "playerctl",
        &format!(
            "[ \"$1\" = --follow ] || exit 1\necho $$ >{}\nexec sleep 60",
            pid.display()
        ),
    );
    let mut process = home
        .command(&["bar", "media-prev"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    wait_until("the helper", || home.read("pid").ends_with('\n'));
    let helper = home.read("pid");
    assert!(is_running(&helper));
    drop(process.stdout.take()); // Waybar goes away
    wait_until("the field to end", || process.try_wait().unwrap().is_some());
    wait_until("the helper to end", || !is_running(&helper));
}

#[test]
fn a_killed_field_takes_its_helper_along() {
    let home = Home::new();
    let pid = home.path("pid");
    home.program(
        "swaync-client",
        &format!(
            "[ \"$1\" = -swb ] || exit 1\necho $$ >{}\nexec sleep 60",
            pid.display()
        ),
    );
    let field = home.field("bell");
    wait_until("the helper", || home.read("pid").ends_with('\n'));
    drop(field);
    wait_until("the helper to end", || !is_running(&home.read("pid")));
}

#[test]
fn media_buttons_follow_the_player() {
    let home = Home::new();
    home.program("playerctl", "[ \"$1\" = --follow ] || { echo Paused; exit; }\nsleep 0.2; echo Playing; echo; exec sleep 60");
    let button = home.field("media-play");
    assert_eq!(
        button.next(),
        serde_json::json!({"text": "\u{f04b}", "class": ["player"]})
    );
    assert_eq!(button.next()["text"], "\u{f04c}");
    assert_eq!(
        button.next(),
        serde_json::json!({"text": "", "class": ["empty"]})
    );
    // The other buttons look the same whether it plays or not.
    let next = home.field("media-next");
    assert_eq!(next.next()["text"], "\u{f04e}");
    assert_eq!(next.next()["class"], serde_json::json!(["empty"]));
}

#[test]
fn a_player_program_that_ends_is_started_again() {
    let home = Home::new();
    home.program("playerctl", "exit 1");
    let button = home.field("media-prev");
    assert_eq!(button.next()["class"], serde_json::json!(["empty"]));
    wait_until("a second start", || {
        home.read("log").matches("--follow").count() > 1
    });
    assert!(button.is_quiet());
}

#[test]
fn odd_titles_stay_valid_json() {
    let home = Home::new();
    home.program("playerctl", r#"[ "$1" = --follow ] && exec sleep 60; printf '%s\n' 'A "B" \ <C> & 東京 - a long title that goes on'"#);
    let info = home.field("media-info").next();
    assert_eq!(
        info["tooltip"],
        r#"A "B" \ <C> & 東京 - a long title that goes on"#
    );
    assert_eq!(info["text"], r#"A "B" \ <C> & 東京 - a lo…"#);
}

#[test]
fn the_bell_turns_red_until_the_panel_opens() {
    let home = Home::new();
    let line = |count: u32| {
        format!(
            r#"echo '{{"text":"{count}","alt":"notification","tooltip":"","class":"notification"}}'"#
        )
    };
    home.program(
        "swaync-client",
        &format!(
            "[ \"$1\" = -swb ] || {{ echo 1; exit; }}\n{}\nsleep 0.3\n{}\nexec sleep 60",
            line(1),
            line(2)
        ),
    );
    let bell = home.field("bell");
    // The one from before Waybar started is nothing new.
    assert_eq!(bell.next()["class"], "none");
    let mut shown = bell.next();
    if shown["class"] == "none" {
        shown = bell.next(); // the first line, with another tooltip
    }
    assert_eq!(
        (&shown["class"], &shown["text"]),
        (&"notification".into(), &"2".into())
    );
    home.run(&["notifications"]);
    assert_eq!(bell.next()["class"], "none");
    assert!(home.read("log").ends_with("swaync-client -t -sw\n"));
}

#[test]
fn the_cpu_field_has_usage_and_any_temperature() {
    let cpu = Home::new().field("cpu").next();
    let text = cpu["text"].as_str().unwrap();
    let tooltip = cpu["tooltip"].as_str().unwrap();
    assert!(text.contains("% "), "{text}");
    assert!(tooltip.starts_with("CPU usage: "), "{tooltip}");
    // Not every computer that runs this has a sensor.
    assert_eq!(text.contains("°C "), tooltip.contains("CPU temp: "));
}

#[test]
fn weather_is_downloaded_cached_and_kept() {
    let home = Home::new();
    fs::create_dir_all(home.path(".config/deskd")).unwrap();
    fs::write(
        home.path(".config/deskd/config.toml"),
        "[weather]\nlocation = \"New York\"\n",
    )
    .unwrap();
    home.program("curl", r"printf '  ☀️   +72°F \n'");
    assert_eq!(home.run(&["lock", "weather"]), "☀️ +72°F\n");
    assert!(
        home.read("log")
            .contains("https://wttr.in/New%20York?format=%c%t&u"),
        "{}",
        home.read("log")
    );
    home.run(&["lock", "weather"]);
    assert_eq!(
        home.read("log").matches("curl").count(),
        1,
        "the cache is fresh"
    );
    let field = home.field("weather").next();
    assert_eq!(
        field,
        serde_json::json!({"text": "☀️ +72°F", "class": ["temp-mild"]})
    );

    // Too old, and the network is down, or an error page comes back.
    let old = std::time::SystemTime::now() - Duration::from_secs(3600);
    for answer in [
        "exit 22",
        "echo 'Unknown location; please try <b>again</b>'",
    ] {
        let cache = fs::File::options()
            .write(true)
            .open(home.path(".cache/hypr-weather"))
            .unwrap();
        cache.set_modified(old).unwrap();
        home.program("curl", answer);
        assert_eq!(home.run(&["lock", "weather"]), "☀️ +72°F\n");
    }
}

#[test]
fn a_mistake_in_the_settings_keeps_the_old_weather() {
    let home = Home::new();
    fs::create_dir_all(home.path(".config/deskd")).unwrap();
    fs::create_dir_all(home.path(".cache")).unwrap();
    fs::write(
        home.path(".config/deskd/config.toml"),
        "[weather]\nlocation = \n",
    )
    .unwrap();
    fs::write(home.path(".cache/hypr-weather"), "☀️ +72°F\n").unwrap();
    home.program("curl", "echo wrong");
    assert_eq!(home.field("weather").next()["text"], "☀️ +72°F");
    assert!(!home.read("log").contains("curl"));
}

#[test]
fn now_playing_is_only_for_the_lock_screen_while_playing() {
    let home = Home::new();
    home.program(
        "playerctl",
        r#"[ "$1" = status ] && echo Playing || echo '♪ A &amp; B — C'"#,
    );
    assert_eq!(home.run(&["lock", "now-playing"]), "♪ A &amp; B — C\n");
    home.program(
        "playerctl",
        r#"[ "$1" = status ] && echo Paused || echo wrong"#,
    );
    assert_eq!(home.run(&["lock", "now-playing"]), "");
}

const OSD: &str = "notify-send -a";

#[test]
fn volume_shows_what_wpctl_says() {
    let home = Home::new();
    home.program("notify-send", "");
    home.program("wpctl", "[ $1 = get-volume ] && echo 'Volume: 0.45'; true");
    home.run(&["volume", "up"]);
    let log = home.read("log");
    assert!(
        log.starts_with("wpctl set-volume -l 1.0 @DEFAULT_AUDIO_SINK@ 5%+\n"),
        "{log}"
    );
    assert!(log.contains(&format!("{OSD} volume -t 1500 -h string:x-canonical-private-synchronous:volume -h int:value:45 Volume 45%")), "{log}");
    home.run(&["volume", "down"]);
    assert!(
        home.read("log")
            .contains("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-\n")
    );
}

#[test]
fn muting_sets_the_light() {
    let home = Home::new();
    home.program("notify-send", "");
    home.program("busctl", "");
    home.program(
        "wpctl",
        "[ $1 = get-volume ] && echo 'Volume: 0.45 [MUTED]'; true",
    );
    home.run(&["volume", "mute"]);
    let log = home.read("log");
    assert!(
        log.contains("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle"),
        "{log}"
    );
    assert!(log.contains("-h int:value:0 Volume Muted"), "{log}");
    assert!(
        log.contains("SetBrightness ssu leds platform::mute 1"),
        "{log}"
    );
    home.run(&["mic", "mute"]);
    let log = home.read("log");
    assert!(
        log.contains("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle"),
        "{log}"
    );
    assert!(log.contains("synchronous:mic Microphone Muted"), "{log}");
}

#[test]
fn brightness_shows_the_percentage() {
    let home = Home::new();
    home.program("notify-send", "");
    home.program(
        "brightnessctl",
        "[ $1 = -m ] && echo 'intel_backlight,backlight,500,35%,1400'; true",
    );
    home.run(&["brightness", "down"]);
    let log = home.read("log");
    assert!(log.contains("brightnessctl set 5%-\n"), "{log}");
    assert!(log.contains("-h int:value:35 Brightness 35%"), "{log}");
}

#[test]
fn a_missing_program_is_named() {
    let home = Home::new();
    let output = home
        .command(&["brightness", "up"])
        .env("PATH", "/nonexistent")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("brightnessctl"));
}

#[test]
fn raising_a_player_reads_its_name() {
    let home = Home::new();
    home.program("playerctl", "echo spotify; echo mpv");
    home.program("busctl", "");
    home.run(&["media", "raise"]);
    assert!(home.read("log").contains(
        "org.mpris.MediaPlayer2.spotify /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2 Raise"
    ));
    let mut nothing = String::new();
    home.program("playerctl", "exit 1");
    home.command(&["media", "raise"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
        .stdout
        .unwrap()
        .read_to_string(&mut nothing)
        .unwrap();
    assert_eq!(nothing, "");
}

/// A battery to run the battery jobs with. They can't reach the real `systemctl`.
fn battery(home: &Home, status: &str, capacity: u32) {
    let battery = home.path("root/sys/class/power_supply/BAT0");
    fs::create_dir_all(&battery).unwrap();
    fs::write(battery.join("status"), status).unwrap();
    fs::write(battery.join("capacity"), capacity.to_string()).unwrap();
    home.program("notify-send", "");
    home.program("systemctl", "");
}

fn run_job(home: &Home, arguments: &[&str]) -> std::process::Output {
    home.command(&[&["run"], arguments].concat())
        .env("DESKD_ROOT", home.path("root"))
        .output()
        .unwrap()
}

#[test]
fn an_almost_empty_battery_suspends_after_a_warning() {
    let home = Home::new();
    battery(&home, "Discharging", 2);
    let start = Instant::now();
    assert!(run_job(&home, &["battery-warn"]).status.success());
    assert!(
        start.elapsed() >= Duration::from_secs(10),
        "time to plug in"
    );
    assert_eq!(
        home.read("log"),
        "notify-send -a battery -u critical -h string:x-canonical-private-synchronous:battery \
         Battery critically low 2% — suspending shortly.\nsystemctl suspend\n"
    );
    assert_eq!(home.read("run/battery-notify.state"), "2\n");
}

#[test]
fn a_dry_run_only_prints_and_keeps_its_own_state() {
    let home = Home::new();
    battery(&home, "Discharging", 2);
    let output = run_job(&home, &["battery-warn", "--dry-run"]);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "would notify (critical): Battery critically low: 2% — suspending shortly.\nwould suspend\n"
    );
    assert_eq!(home.read("log"), "");
    assert!(!home.path("run/battery-notify.state").exists());
}

#[test]
fn a_battery_warning_that_cannot_work_fails() {
    let home = Home::new();
    home.program("systemctl", "");
    fs::create_dir(home.path("root")).unwrap();
    let output = run_job(&home, &["battery-warn"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no battery"));
}
