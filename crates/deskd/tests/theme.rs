//! `deskd theme` as a whole command, with stand-ins for what tells the real desktop.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use std::{fs, thread};

use deskd_testing::Compositor;

fn write(home: &Path, path: &str, text: &str) {
    let path = home.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn ended(pid: &str) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat.contains(") Z "),
        Err(_) => true,
    }
}

/// As with Ctrl+C, which only reaches deskd, as each hook has a process group of its own.
#[test]
fn a_hook_ends_with_the_command() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path();
    for name in ["gsettings", "pkill", "notify-send"] {
        write(home, &format!("bin/{name}"), "#!/bin/sh\n");
    }
    let themes = "[a]\nlabel = \"A\"\nmode = \"dark\"\n";
    write(home, ".config/deskd/themes.toml", themes);
    write(home, ".config/waybar/colors-a.css", "");
    write(home, ".config/hypr/themes/a.lua", "");
    // One that doesn't end when asked to.
    let hook = "#!/bin/sh\ntrap '' TERM\nsleep 60 &\necho $! >\"$HOME/part\"\n\
                mv \"$HOME/part\" \"$HOME/pid\"\nwait\n";
    write(home, ".config/deskd/hooks/theme.d/slow", hook);
    let mut deskd = Command::new(env!("CARGO_BIN_EXE_deskd"))
        .args(["theme", "a"])
        .env_clear()
        .env("HOME", home)
        .env("PATH", format!("{}:/usr/bin", home.join("bin").display()))
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !home.join("pid").exists() {
        assert!(start.elapsed() < Duration::from_secs(5), "no hook started");
        thread::sleep(Duration::from_millis(20));
    }
    deskd.kill().unwrap();
    deskd.wait().unwrap();
    let pid = fs::read_to_string(home.join("pid")).unwrap();
    let killed = Instant::now();
    while !ended(pid.trim()) {
        assert!(killed.elapsed() < Duration::from_secs(4), "the hook runs");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn tells_that_hyprland_did_not_reload() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path();
    for name in ["gsettings", "pkill", "notify-send"] {
        write(home, &format!("bin/{name}"), "#!/bin/sh\n");
    }
    let themes = "[a]\nlabel = \"A\"\nmode = \"dark\"\n";
    write(home, ".config/deskd/themes.toml", themes);
    write(home, ".config/waybar/colors-a.css", "");
    write(home, ".config/hypr/themes/a.lua", "");
    fs::create_dir_all(home.join("hypr/x")).unwrap();
    let hyprland = Compositor::default();
    hyprland.reply("/reload", "error: line 3");
    hyprland.listen(&home.join("hypr/x"));
    let output = Command::new(env!("CARGO_BIN_EXE_deskd"))
        .args(["theme", "a"])
        .env_clear()
        .env("HOME", home)
        .env("PATH", format!("{}:/usr/bin", home.join("bin").display()))
        .env("XDG_RUNTIME_DIR", home)
        .env("HYPRLAND_INSTANCE_SIGNATURE", "x")
        .output()
        .unwrap();
    let problem = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success());
    assert!(
        problem.contains("didn't reload: error: line 3"),
        "{problem}"
    );
}
