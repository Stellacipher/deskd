//! The example hooks, in a home of their own and with stand-ins for what they call.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One test at a time: a program that another starts while a stand-in is being written
/// would hold that open, and then it can't run.
static ALONE: Mutex<()> = Mutex::new(());

struct Home {
    folder: tempfile::TempDir,
    _alone: MutexGuard<'static, ()>,
}

impl Home {
    fn new() -> Self {
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let home = Self {
            folder: tempfile::tempdir().unwrap(),
            _alone: alone,
        };
        for name in ["systemctl", "nautilus", "swaync-client", "timeout"] {
            home.program(name, "");
        }
        home.program("pgrep", "exit 1");
        home
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.path(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap_or_default()
    }

    fn link(&self, path: &str) -> PathBuf {
        fs::read_link(self.path(path)).unwrap_or_default()
    }

    fn program(&self, name: &str, commands: &str) {
        let text = format!("#!/bin/sh\necho \"{name} $*\" >>\"$HOME/log\"\n{commands}\n");
        self.write(&format!("bin/{name}"), &text);
        let file = self.path(&format!("bin/{name}"));
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Run an example for the theme `nord`. Returns whether it succeeded.
    fn run(&self, name: &str, variables: &[(&str, &str)]) -> bool {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hooks/theme.d");
        let path = format!("{}:/usr/bin:/bin", self.path("bin").display());
        Command::new(examples.join(name))
            .env_clear()
            .env("HOME", self.folder.path())
            .env("PATH", path)
            .env("DESKD_THEME", "nord")
            .env("DESKD_MODE", "dark")
            .envs(variables.iter().copied())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }
}

const ZED: &str = ".config/zed/settings.json";

#[test]
fn zed_keeps_everything_else() {
    let home = Home::new();
    let nord = [("DESKD_EXTRA_ZED", "Nord")];
    assert!(home.run("zed", &nord), "without Zed");
    assert!(!home.path(ZED).exists());
    let text = "{\n  // \"mine\"\n  \"theme\" : \"One Dark\",\n  \"x\": \"One Dark\"\n}";
    home.write(ZED, text);
    assert!(home.run("zed", &[]));
    assert_eq!(home.read(ZED), text);
    assert!(home.run("zed", &nord));
    assert_eq!(
        home.read(ZED),
        "{\n  // \"mine\"\n  \"theme\" : \"Nord\",\n  \"x\": \"One Dark\"\n}"
    );
    for other in ["{}", "{\"theme\": {\"light\": \"a\"}}"] {
        home.write(ZED, other);
        assert!(home.run("zed", &nord));
        assert_eq!(home.read(ZED), other);
    }
}

#[test]
fn zed_takes_odd_names() {
    let home = Home::new();
    home.write(ZED, "{\"theme\": \"x\"}");
    assert!(home.run("zed", &[("DESKD_EXTRA_ZED", "A & B/C|D")]));
    assert_eq!(home.read(ZED), "{\"theme\": \"A & B/C|D\"}");
}

#[test]
fn zed_finds_the_value_wherever_it_is() {
    let home = Home::new();
    let nord = [("DESKD_EXTRA_ZED", "Nord")];
    home.write(ZED, "{\n  \"theme\":\n    \"x\"\n}\n");
    assert!(home.run("zed", &nord));
    assert_eq!(home.read(ZED), "{\n  \"theme\":\n    \"Nord\"\n}\n");
    // The first one is a light and dark pair, and the other is something else's.
    let pair = "{\"theme\": {\"light\": \"a\"}, \"p\": {\"theme\": \"y\"}}";
    home.write(ZED, pair);
    assert!(home.run("zed", &nord));
    assert_eq!(home.read(ZED), pair);
}

#[test]
fn zed_writes_only_changes() {
    let home = Home::new();
    home.write(ZED, "{\"theme\": \"Nord\"}");
    let number = || fs::metadata(home.path(ZED)).unwrap().ino();
    let before = number();
    assert!(home.run("zed", &[("DESKD_EXTRA_ZED", "Nord")]));
    assert_eq!(number(), before, "it was replaced");
}

#[test]
fn alacritty_writes_through_a_link() {
    let home = Home::new();
    home.write(".config/alacritty/nord.toml", "nord");
    home.write("dotfiles/colors.toml", "old");
    let real = home.path("dotfiles/colors.toml");
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&real, home.path(".config/alacritty/theme.toml")).unwrap();
    assert!(home.run("alacritty", &[]));
    assert_eq!(home.link(".config/alacritty/theme.toml"), real);
    assert_eq!(home.read("dotfiles/colors.toml"), "nord");
    let mode = fs::metadata(real).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_name_can_start_with_a_dash() {
    let home = Home::new();
    home.write(".config/alacritty/-n.toml", "dash");
    home.write(".config/rofi/-n.rasi", "dash");
    let dash = [("DESKD_THEME", "-n")];
    assert!(home.run("alacritty", &dash) && home.run("rofi", &dash));
    assert_eq!(home.read(".config/alacritty/theme.toml"), "dash");
    assert_eq!(home.read(".config/rofi/theme.rasi"), "dash");
}

#[test]
fn alacritty_and_rofi_use_the_palette() {
    let home = Home::new();
    for name in ["nord", "other"] {
        home.write(&format!(".config/alacritty/{name}.toml"), name);
        home.write(&format!(".config/rofi/{name}.rasi"), name);
    }
    let check = |name: &str| {
        assert_eq!(home.read(".config/alacritty/theme.toml"), name);
        let link = home.link(".config/rofi/theme.rasi");
        assert_eq!(link, Path::new(&format!("{name}.rasi")));
    };
    assert!(home.run("alacritty", &[]) && home.run("rofi", &[]));
    check("nord");
    let other = [("DESKD_EXTRA_PALETTE", "other")];
    assert!(home.run("alacritty", &other) && home.run("rofi", &other));
    check("other");
    let missing = [("DESKD_EXTRA_PALETTE", "missing")];
    assert!(!home.run("alacritty", &missing) && !home.run("rofi", &missing));
    check("other");
    let files = fs::read_dir(home.path(".config/alacritty")).unwrap();
    assert_eq!(files.count(), 3, "nothing is left behind");
}

#[test]
fn swaync_reloads() {
    let home = Home::new();
    home.program("timeout", "exit 1"); // as if swaync didn't run
    assert!(home.run("swaync", &[]));
    assert_eq!(home.read("log"), "timeout 2 swaync-client -rs\n");
}

const GTK: &str = ".config/gtk-3.0/settings.ini";

#[test]
fn gtk_follows_the_mode() {
    let home = Home::new();
    for mode in ["light", "dark"] {
        home.write(&format!(".config/gtk-3.0/settings-{mode}.ini"), mode);
    }
    symlink("settings-dark.ini", home.path(GTK)).unwrap();
    let light = [("DESKD_MODE", "light")];
    assert!(home.run("gtk", &light));
    assert_eq!(home.link(GTK), Path::new("settings-light.ini"));
    let log = home.read("log");
    let portal = "xdg-desktop-portal-gtk.service";
    for action in ["reset-failed", "restart"] {
        let call = format!("systemctl --user {action} {portal}\n");
        assert!(log.contains(&call), "{log}");
    }
    assert!(!log.contains("nautilus -q"), "{log}");

    home.program("pgrep", "");
    home.program("systemctl", "exit 1");
    assert!(home.run("gtk", &[]));
    assert_eq!(home.link(GTK), Path::new("settings-dark.ini"));
    assert!(home.read("log").contains("nautilus -q\n"));
}

#[test]
fn gtk_leaves_a_file_of_the_users_own() {
    let home = Home::new();
    home.write(GTK, "mine");
    home.write(".config/gtk-3.0/settings-dark.ini", "dark");
    assert!(home.run("gtk", &[]));
    assert_eq!(home.read(GTK), "mine");
    assert!(!home.path(GTK).is_symlink());
}
