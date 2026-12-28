use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use super::*;

const REFUSED: &str = "error: settings rejected";

fn speed(value: f64) -> Speed {
    Speed::try_from(value).unwrap()
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// A temporary home, with a stand-in for Hyprland.
struct Home {
    folder: tempfile::TempDir,
    store: Store,
    evals: Arc<Mutex<Vec<String>>>,
}

impl Home {
    fn new(reply: &'static str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
        let evals = Arc::new(Mutex::new(Vec::new()));
        let log = evals.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut buffer = [0; 4096];
                let count = stream.read(&mut buffer).unwrap();
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buffer[..count]).into_owned());
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        let hypr = Some(Hypr::at(folder.path().to_owned()));
        let store = Store::new(paths(&folder), hypr);
        Self {
            folder,
            store,
            evals,
        }
    }

    fn toml(&self) -> PathBuf {
        self.folder.path().join("config/deskd/pointer.toml")
    }

    fn state(&self) -> PathBuf {
        self.folder.path().join("state/hypr/pointer.conf")
    }

    fn write(&self, path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn evals(&self) -> usize {
        self.evals.lock().unwrap().len()
    }
}

fn paths(folder: &tempfile::TempDir) -> Paths {
    Paths {
        config: folder.path().join("config/deskd"),
        state: folder.path().join("state"),
        user_config: folder.path().join("config"),
        root: folder.path().join("root"),
        cache: folder.path().join("cache"),
        home: folder.path().join("home"),
    }
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap()
}

fn with_scroll(value: f64) -> PointerConfig {
    let mut config = PointerConfig::default();
    config.mouse.scroll = speed(value);
    config
}

#[test]
fn accepts_the_range() {
    for (text, value) in [
        ("0.1", 0.1),
        ("10.0", 10.0),
        ("10", 10.0),
        (" 2.5 ", 2.5),
        (".5", 0.5),
        ("1.", 1.0),
    ] {
        assert_eq!(Speed::parse(text), Some(speed(value)), "{text:?}");
    }
}

#[test]
fn rejects_everything_else() {
    for text in [
        "", "abc", "0", "0.09", "10.01", "-1", "nan", "inf", "1e0", "1,5", "1 2", "+1", ".",
    ] {
        assert_eq!(Speed::parse(text), None, "{text:?}");
    }
    assert!(Speed::try_from(f64::NAN).is_err());
}

#[test]
fn steps() {
    for (value, by, expected) in [
        (1.0, 1, 1.1),
        (0.3, -1, 0.2),
        (0.1, -1, 0.1),
        (2.0, 1, 2.5),
        (2.0, -1, 1.9),
        (2.5, -1, 2.0),
        (9.8, 1, 10.0),
        (10.0, 1, 10.0),
    ] {
        assert_eq!(speed(value).step(by), speed(expected), "{value} {by}");
    }
}

#[test]
fn round_trip() {
    let mut config = PointerConfig::default();
    config.mouse.sensitivity = speed(2.5);
    config.trackpad.natural_scroll = true;
    let pads = strings(&["pad-a", "pad-b"]);
    let text = render(&config, &pads);
    assert!(text.contains("\nmouse_sensitivity\t2.5\n"), "{text}");
    assert!(text.contains("\nnatural_scroll\ton\n"), "{text}");
    assert_eq!(parse_old(&text), (config, pads));
}

#[test]
fn skips_bad_lines() {
    let text = "# note\nnonsense\nmouse_scroll\t50\ntrackpad_scroll\tx\nnatural_scroll\tmaybe\n\
                unknown\t1.0\ntrackpad\t\ntap_to_click\ton\n";
    let mut expected = PointerConfig::default();
    expected.trackpad.tap_to_click = true;
    assert_eq!(parse_old(text), (expected, vec![]));
}

#[test]
fn matches_hyprland_names() {
    let mice = strings(&[
        "elan06c9:00-04f3:320b-mouse",
        "elan06c9:00-04f3:320b-touchpad",
        "usb-mouse",
    ]);
    let kernel = strings(&["ELAN06C9:00 04F3:320B Touchpad"]);
    assert_eq!(match_trackpads(&kernel, &mice), [mice[1].clone()]);
}

#[test]
fn matches_numbered_duplicates() {
    let mice = strings(&["pad", "pad-1", "pad-mouse", "pad-"]);
    assert_eq!(match_trackpads(&strings(&["Pad"]), &mice), ["pad", "pad-1"]);
}

#[test]
fn no_trackpads() {
    assert!(match_trackpads(&[], &strings(&["usb-mouse"])).is_empty());
}

#[test]
fn range_mistake_names_the_line() {
    let home = Home::new("ok");
    home.write(home.toml(), "[mouse]\nscroll = 50\n");
    let error = home.store.load().unwrap_err();
    assert_eq!(error.line, Some(2));
    assert!(error.message.contains("0.1 to 10"), "{error}");
}

#[test]
fn whole_numbers_are_accepted() {
    let home = Home::new("ok");
    home.write(home.toml(), "[mouse]\nscroll = 2\n");
    assert_eq!(home.store.load(), Ok(with_scroll(2.0)));
}

#[test]
fn save_changes_one_key() {
    let home = Home::new("ok");
    home.write(
        home.toml(),
        "# mine\n[mouse]\nsensitivity = 2.0\nscroll = 1.5 # fast\n",
    );
    let old = home.store.load().unwrap();
    let mut new = old.clone();
    new.mouse.scroll = speed(3.0);
    home.store.save(&old, &new, &strings(&["pad"])).unwrap();
    assert_eq!(
        read(home.toml()),
        "# mine\n[mouse]\nsensitivity = 2.0\nscroll = 3.0 # fast\n"
    );
    assert_eq!(parse_old(&read(home.state())), (new, strings(&["pad"])));
    assert_eq!(home.store.known_trackpads(), ["pad"]);
    assert_eq!(home.evals(), 1);
}

#[test]
fn default_values_leave_the_toml() {
    let home = Home::new("ok");
    home.write(home.toml(), "[mouse]\nscroll = 2.0\n");
    home.store
        .save(&with_scroll(2.0), &PointerConfig::default(), &[])
        .unwrap();
    assert_eq!(read(home.toml()), "[mouse]\n");
}

#[test]
fn rejected_change_is_undone() {
    let home = Home::new(REFUSED);
    home.write(home.toml(), "[mouse]\nscroll = 2.0\n");
    home.write(home.state(), "mouse_scroll\t2.0\n");
    let result = home.store.save(&with_scroll(2.0), &with_scroll(3.0), &[]);
    assert_eq!(result, Err("Hyprland rejected that setting".into()));
    assert_eq!(read(home.toml()), "[mouse]\nscroll = 2.0\n");
    assert_eq!(read(home.state()), "mouse_scroll\t2.0\n");
    assert_eq!(home.evals(), 2);
}

#[test]
fn rejected_first_change_leaves_no_file() {
    let home = Home::new(REFUSED);
    assert!(
        home.store
            .save(&PointerConfig::default(), &with_scroll(3.0), &[])
            .is_err()
    );
    assert!(!home.toml().exists());
    assert!(!home.state().exists());
}

#[test]
fn broken_toml_is_not_overwritten() {
    let home = Home::new("ok");
    home.write(home.toml(), "[mouse]\nscroll = \n");
    let problem = home
        .store
        .save(&with_scroll(1.0), &with_scroll(3.0), &[])
        .unwrap_err();
    assert!(problem.starts_with("pointer.toml, line 2: "), "{problem}");
    assert_eq!(read(home.toml()), "[mouse]\nscroll = \n");
    assert!(!home.state().exists());
    assert_eq!(home.evals(), 0);
}

#[test]
fn failed_toml_write_is_undone() {
    let home = Home::new("ok");
    // A folder in its place can be neither read nor replaced.
    fs::create_dir_all(home.toml()).unwrap();
    assert!(
        home.store
            .save(&with_scroll(1.0), &with_scroll(3.0), &[])
            .is_err()
    );
    assert!(!home.state().exists());
}

#[test]
fn saves_without_hyprland() {
    for hypr in [None, Some(Hypr::at("/nonexistent".into()))] {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(paths(&folder), hypr);
        store
            .save(&PointerConfig::default(), &with_scroll(3.0), &[])
            .unwrap();
        assert_eq!(store.load(), Ok(with_scroll(3.0)));
        assert_eq!(
            parse_old(&read(folder.path().join("state/hypr/pointer.conf"))).0,
            with_scroll(3.0)
        );
    }
}

#[test]
fn finds_connected_trackpads() {
    let home = Home::new(r#"{"mice":[{"name":"some-pad"},{"name":"usb-mouse"}]}"#);
    let root = home.folder.path().join("root");
    for (event, number, name, touchpad) in [
        ("event1", "13:65", "Some Pad", 1),
        ("event2", "13:66", "USB Mouse", 0),
    ] {
        home.write(
            root.join("sys/class/input").join(event).join("dev"),
            &format!("{number}\n"),
        );
        home.write(
            root.join("sys/class/input").join(event).join("device/name"),
            &format!("{name}\n"),
        );
        home.write(
            root.join(format!("run/udev/data/c{number}")),
            &format!("E:ID_INPUT_TOUCHPAD={touchpad}\n"),
        );
    }
    assert_eq!(home.store.connected_trackpads(), ["some-pad"]);
}

#[test]
fn sync_catches_up_with_the_toml() {
    let home = Home::new("ok");
    // Without a TOML, Hyprland keeps using its own defaults or the Python menu's file.
    home.store.sync(&PointerConfig::default(), &[]).unwrap();
    assert!(!home.state().exists());
    home.write(home.toml(), "[mouse]\nscroll = 2.0\n");
    home.store.sync(&with_scroll(2.0), &[]).unwrap();
    home.store.sync(&with_scroll(2.0), &[]).unwrap();
    assert_eq!(home.evals(), 1, "nothing changed the second time");
    assert_eq!(home.store.last_applied(), Some(with_scroll(2.0)));
}

#[test]
fn import_converts_once() {
    let home = Home::new("ok");
    assert!(!home.store.import().unwrap(), "nothing to import");
    home.write(
        home.folder.path().join("config/hypr/pointer.conf"),
        "mouse_scroll\t3.0\ntap_to_click\ton\ntrackpad\tpad\n",
    );
    assert!(home.store.import().unwrap());
    assert_eq!(
        read(home.toml()),
        "[mouse]\nscroll = 3.0\n\n[trackpad]\ntap_to_click = true\n"
    );
    assert_eq!(home.store.known_trackpads(), ["pad"]);
    home.write(home.toml(), "# mine\n");
    assert!(!home.store.import().unwrap());
    assert_eq!(read(home.toml()), "# mine\n");
}

#[test]
fn defaults_match_pointer_lua() {
    let Ok(paths) = Paths::from_env() else { return };
    let Ok(lua) = fs::read_to_string(paths.user_config.join("hypr/pointer.lua")) else {
        return;
    };
    let block = lua
        .split_once("local values = {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let text: String = block
        .lines()
        .filter_map(|line| line.trim().trim_end_matches(',').split_once('='))
        .map(|(name, value)| {
            let value = value.trim().replace("true", "on").replace("false", "off");
            format!("{}\t{value}\n", name.trim())
        })
        .collect();
    assert_eq!(text.lines().count(), 6);
    let rendered = render(&PointerConfig::default(), &[]);
    let mut expected: Vec<_> = rendered
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    let mut found: Vec<_> = text.lines().collect();
    expected.sort_unstable();
    found.sort_unstable();
    assert_eq!(found, expected);
}
