//! Runs the process that tries a change of the displays, with a stand-in Hyprland.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use deskd_testing::Compositor;
use serde_json::{Value, json};

const OLD: (u32, &str) = (1200, "60.01");
const NEW: (u32, &str) = (1080, "144.00");

struct Trial {
    home: tempfile::TempDir,
    hyprland: Compositor,
    process: Child,
    output: BufReader<std::process::ChildStdout>,
}

fn state(mode: (u32, &str)) -> Value {
    json!({"rule": {"mode": format!("1920x{}@{}", mode.0, mode.1)}, "off": false})
}

fn show(hyprland: &Compositor, mode: (u32, &str)) {
    let rate: f64 = mode.1.parse().unwrap();
    let monitor = json!({
        "id": 0, "name": "eDP-1", "description": "Maker", "width": 1920, "height": mode.0,
        "refreshRate": rate, "scale": 1, "transform": 0, "disabled": false, "mirrorOf": "none",
        "availableModes": ["1920x1200@60.01Hz", "1920x1080@144.00Hz"],
    });
    hyprland.answer("monitors all", &json!([monitor]));
}

impl Trial {
    fn start(then: &str, prepare: impl FnOnce(&Compositor)) -> Self {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("hypr/x");
        fs::create_dir_all(&folder).unwrap();
        let hyprland = Compositor::default();
        show(&hyprland, NEW); // what it switches to
        prepare(&hyprland);
        hyprland.listen(&folder);
        let trial = json!({"name": "eDP-1", "key": "desc:Maker", "old": state(OLD),
                           "new": state(NEW), "then": then});
        let mut process = Command::new(env!("CARGO_BIN_EXE_deskd"))
            .args(["run", "display-trial", &trial.to_string()])
            .env_clear()
            .env("HOME", home.path())
            .env("XDG_RUNTIME_DIR", home.path())
            .env("HYPRLAND_INSTANCE_SIGNATURE", "x")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(process.stdout.take().unwrap());
        Self {
            home,
            hyprland,
            process,
            output,
        }
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line
    }

    /// The modes it asked for so far.
    fn modes(&self) -> Vec<String> {
        let commands = self.hyprland.commands().into_iter();
        let mode = |text: String| {
            Some(
                text.split("mode = \"")
                    .nth(1)?
                    .split('"')
                    .next()?
                    .to_owned(),
            )
        };
        commands.filter_map(mode).collect()
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.home.path().join(path)).unwrap_or_default()
    }

    /// Answer, let it end, and return the modes that it asked for and what it saved.
    fn answer(mut self, answer: &str) -> (Vec<String>, String) {
        assert_eq!(self.line(), "applied\t\n");
        let modes = self.modes();
        assert_eq!(modes, ["1920x1080@144.00"]);
        show(&self.hyprland, if answer == "keep\n" { NEW } else { OLD });
        let mut input = self.process.stdin.take().unwrap();
        input.write_all(answer.as_bytes()).unwrap();
        drop(input);
        self.end_with(match answer {
            "keep\n" => "saved\t\ndone\t\n",
            _ => "done\t\n",
        })
    }

    fn end(self) -> (Vec<String>, String) {
        self.end_with("done\t\n")
    }

    fn end_with(mut self, expected: &str) -> (Vec<String>, String) {
        let mut rest = String::new();
        self.output.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, expected);
        assert!(self.process.wait().unwrap().success());
        (self.modes(), self.read(".config/deskd/display.toml"))
    }
}

const SAVED: &str = "[\"desc:Maker\"]\nmode = \"1920x1080@144.00\"\n";

#[test]
fn keeps_a_change() {
    let trial = Trial::start("Save", |_| {});
    assert_eq!(trial.answer("keep\n"), (vec![], SAVED.into()));
}

#[test]
fn tells_that_a_change_was_not_saved() {
    let mut trial = Trial::start("Save", |_| {});
    assert_eq!(trial.line(), "applied\t\n");
    fs::write(trial.home.path().join(".config"), "in the way").unwrap();
    let mut input = trial.process.stdin.take().unwrap();
    input.write_all(b"keep\n").unwrap();
    let line = trial.line();
    assert!(line.starts_with("unsaved\t") && line.len() > 9, "{line:?}");
    trial.end();
}

#[test]
fn undoes_it_if_the_menu_is_gone_or_says_no() {
    for answer in ["", "undo\n"] {
        let undone = vec!["1920x1200@60.01".to_owned()];
        let trial = Trial::start("Save", |_| {});
        assert_eq!(trial.answer(answer), (undone, String::new()));
    }
}

#[test]
fn undoes_it_without_an_answer() {
    let start = Instant::now();
    let mut trial = Trial::start("Save", |_| {});
    let input = trial.process.stdin.take(); // stays open
    assert_eq!(trial.line(), "applied\t\n");
    show(&trial.hyprland, OLD);
    let (modes, saved) = trial.end();
    drop(input);
    assert!(start.elapsed() > Duration::from_secs(14));
    assert_eq!(
        (modes.last().unwrap().as_str(), saved.as_str()),
        ("1920x1200@60.01", "")
    );
}

#[test]
fn undoes_what_hyprland_refuses() {
    let mut trial = Trial::start("Save", |hyprland| hyprland.reply("/eval", "error: no"));
    assert_eq!(trial.line(), "problem\tHyprland rejected the settings\n");
    let (modes, saved) = trial.end();
    assert_eq!((modes.len(), saved.as_str()), (2, ""));
}

#[test]
fn undoes_what_did_not_happen() {
    let mut trial = Trial::start("Save", |hyprland| show(hyprland, OLD));
    let problem = "problem\tThe display did not switch to 1920x1080@144.00 Hz\n";
    assert_eq!(trial.line(), problem);
    assert_eq!(trial.end().1, "");
}

#[test]
fn does_not_save_a_display_that_is_off() {
    let trial = Trial::start("LeaveIt", |_| {});
    assert_eq!(trial.answer("keep\n"), (vec![], String::new()));
}
