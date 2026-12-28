//! Runs the program in a temporary home.

use std::fs;
use std::process::{Command, Output};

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
    let output = home.run(&["config", "check"]);
    assert_eq!(output.status.code(), Some(1));
    let problems = stderr(&output);
    assert!(problems.contains("look.toml, line 2: "), "{problems}");
    assert!(problems.contains("pointer.toml, line 3: "), "{problems}");
}

#[test]
fn unknown_menu_lists_the_known_ones() {
    for command in ["toggle", "open"] {
        let output = Home::new().run(&[command, "nope"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("nope"), "{}", stderr(&output));
        assert!(stderr(&output).contains("pointer"), "{}", stderr(&output));
    }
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
