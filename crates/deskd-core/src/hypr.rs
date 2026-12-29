//! Requests to Hyprland over its socket.

use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

/// The bar's height until Waybar has started.
const DEFAULT_BAR_HEIGHT: i32 = 29;
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct Hypr {
    dir: PathBuf,
}

impl Hypr {
    /// The running Hyprland, if this was started from it.
    pub fn from_env() -> Option<Self> {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        Some(Self::at(runtime.join("hypr").join(instance)))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn request(&self, command: &str) -> io::Result<String> {
        let mut stream = UnixStream::connect(self.dir.join(".socket.sock"))?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        stream.write_all(command.as_bytes())?;
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply)?;
        Ok(String::from_utf8_lossy(&reply).into_owned())
    }

    /// Hyprland's events as they happen, one per line. Reading never waits.
    pub fn events(&self) -> io::Result<UnixStream> {
        let events = UnixStream::connect(self.dir.join(".socket2.sock"))?;
        events.set_nonblocking(true)?;
        Ok(events)
    }

    /// Ask for something as JSON.
    pub fn query(&self, what: &str) -> io::Result<Value> {
        Ok(serde_json::from_str(&self.request(&format!("j/{what}"))?)?)
    }

    /// Run Lua in Hyprland. The error holds its reason.
    pub fn eval(&self, lua: &str) -> Result<(), EvalError> {
        self.answered(&format!("/eval {lua}"))
    }

    fn answered(&self, request: &str) -> Result<(), EvalError> {
        match self.request(request) {
            Ok(reply) if reply.trim() == "ok" => Ok(()),
            Ok(reply) => Err(EvalError::Rejected(reply)),
            Err(error) => Err(EvalError::Unreachable(error.to_string())),
        }
    }

    /// Start a program that goes on without deskd, as a keybind would. One started from
    /// here would end whenever deskd restarts.
    pub fn exec(&self, words: &[&str]) -> Result<(), EvalError> {
        let words: Vec<String> = words
            .iter()
            .map(|word| format!("'{}'", word.replace('\'', r"'\''")))
            .collect();
        let line = words.join(" ").replace('\\', r"\\").replace('"', r#"\""#);
        let line = line.replace('\n', r"\n");
        self.answered(&format!("/dispatch hl.dsp.exec_cmd(\"{line}\")"))
    }

    /// The names of the connected mice and trackpads.
    pub fn mice(&self) -> io::Result<Vec<String>> {
        let devices = self.query("devices")?;
        let mice = devices["mice"].as_array().into_iter().flatten();
        Ok(mice
            .filter_map(|mouse| Some(mouse["name"].as_str()?.to_owned()))
            .collect())
    }

    /// The screens that are on.
    pub fn screens(&self) -> io::Result<Vec<Screen>> {
        let screens = self.query("monitors")?;
        Ok(screens
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Screen::parse)
            .collect())
    }

    /// The focused screen, where menus open, and the space Waybar takes at its top.
    pub fn place(&self) -> (Option<Screen>, i32) {
        let screens = self.screens().unwrap_or_default();
        let height = self.bar_height(&screens);
        (screens.into_iter().find(|screen| screen.focused), height)
    }

    fn bar_height(&self, screens: &[Screen]) -> i32 {
        let Ok(layers) = self.query("layers") else {
            return DEFAULT_BAR_HEIGHT;
        };
        let height = |screen: &Screen| Some(Bar::on(&layers, &screen.name)?.bottom - screen.y);
        let focused = screens.iter().find(|screen| screen.focused);
        focused
            .and_then(height)
            .or_else(|| screens.iter().find_map(height))
            .unwrap_or(DEFAULT_BAR_HEIGHT)
    }
}

/// A screen, in the coordinates that Hyprland gives for layers and the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// The port.
    pub name: String,
    pub focused: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// The number of the workspace that it shows.
    pub workspace: Option<i64>,
}

impl Screen {
    fn parse(screen: &Value) -> Option<Self> {
        let number = |key: &str| screen[key].as_f64();
        let scale = number("scale").filter(|scale| *scale > 0.0)?;
        let size = |key| Some((number(key)? / scale).round() as i32);
        let (mut width, mut height) = (size("width")?, size("height")?);
        // Turned by 90 or 270 degrees.
        if screen["transform"].as_i64()? % 2 == 1 {
            std::mem::swap(&mut width, &mut height);
        }
        Some(Self {
            name: screen["name"].as_str()?.to_owned(),
            focused: screen["focused"] == true,
            x: number("x")? as i32,
            y: number("y")? as i32,
            width,
            height,
            workspace: screen["activeWorkspace"]["id"].as_i64(),
        })
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

/// Waybar on one screen.
#[derive(Debug, PartialEq)]
pub struct Bar {
    pub pid: i32,
    /// It hides by moving below the windows, to level 0 or 1.
    pub visible: bool,
    /// Its lower end.
    pub bottom: i32,
}

impl Bar {
    /// Find it among Hyprland's layers.
    pub fn on(layers: &Value, screen: &str) -> Option<Self> {
        let levels = layers[screen]["levels"].as_object()?;
        levels.iter().find_map(|(level, layers)| {
            let mut layers = layers.as_array()?.iter();
            let bar = layers.find(|layer| layer["namespace"] == "waybar")?;
            Some(Self {
                pid: bar["pid"].as_i64()?.try_into().ok()?,
                visible: level.as_str() > "1",
                bottom: (bar["y"].as_i64()? + bar["h"].as_i64()?).try_into().ok()?,
            })
        })
    }
}

/// Why Lua didn't run.
#[derive(Debug, PartialEq)]
pub enum EvalError {
    /// Hyprland refused it.
    Rejected(String),
    /// Hyprland didn't answer.
    Unreachable(String),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(reason) => write!(f, "Hyprland refused it: {}", reason.trim()),
            Self::Unreachable(reason) => write!(f, "Hyprland didn't answer: {reason}"),
        }
    }
}

impl std::error::Error for EvalError {}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::thread::{self, JoinHandle};

    use super::*;

    /// Answers one request and returns what was asked.
    fn answer(reply: &'static str) -> (tempfile::TempDir, Hypr, JoinHandle<String>) {
        let folder = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
        let asked = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0; 4096];
            let count = stream.read(&mut buffer).unwrap();
            stream.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&buffer[..count]).into_owned()
        });
        let hypr = Hypr::at(folder.path().to_owned());
        (folder, hypr, asked)
    }

    #[test]
    fn eval_accepts_only_ok() {
        let (_folder, hypr, asked) = answer("ok");
        assert_eq!(hypr.eval("local x = 1"), Ok(()));
        assert_eq!(asked.join().unwrap(), "/eval local x = 1");

        let (_folder, hypr, _asked) = answer("error: x");
        assert_eq!(hypr.eval("x"), Err(EvalError::Rejected("error: x".into())));
    }

    #[test]
    fn eval_tells_no_answer_from_a_refusal() {
        let hypr = Hypr::at("/nonexistent".into());
        assert!(matches!(hypr.eval("x"), Err(EvalError::Unreachable(_))));
    }

    #[test]
    fn exec_keeps_odd_arguments_together() {
        let (_folder, hypr, asked) = answer("ok");
        hypr.exec(&["a", "it's \"x\" \\n"]).unwrap();
        assert_eq!(
            asked.join().unwrap(),
            r#"/dispatch hl.dsp.exec_cmd("'a' 'it'\\''s \"x\" \\n'")"#
        );
    }

    #[test]
    fn finds_the_bar_and_whether_it_shows() {
        let layers = |level: &str| {
            serde_json::json!({"M": {"levels": {"0": [], level: [
                {"namespace": "other", "pid": 1, "y": 0, "h": 5},
                {"namespace": "waybar", "pid": 42, "y": 2, "h": 27}]}}})
        };
        let bar = |visible| {
            Some(Bar {
                pid: 42,
                visible,
                bottom: 29,
            })
        };
        assert_eq!(Bar::on(&layers("3"), "M"), bar(true));
        assert_eq!(Bar::on(&layers("1"), "M"), bar(false));
        assert_eq!(Bar::on(&layers("1"), "N"), None);
    }

    #[test]
    fn screens_have_the_size_that_programs_see() {
        let screen = |transform| {
            Screen::parse(
                &serde_json::json!({"name": "A", "focused": true, "x": -10, "y": 5,
                "width": 2560, "height": 1440, "scale": 1.6, "transform": transform}),
            )
            .unwrap()
        };
        assert_eq!((screen(0).width, screen(0).height), (1600, 900));
        assert_eq!((screen(3).width, screen(3).height), (900, 1600));
        assert!(screen(0).contains(-10, 5) && screen(0).contains(1589, 904));
        assert!(!screen(0).contains(1590, 5) && !screen(0).contains(0, 4));
    }

    #[test]
    fn bar_height_is_that_on_the_focused_screen() {
        let layers = r#"{"A":{"levels":{"2":[{"y":2,"h":30,"namespace":"waybar","pid":1}]}},
            "B":{"levels":{"2":[{"y":-1078,"h":40,"namespace":"waybar","pid":1}]}}}"#;
        let monitors = |focused: &str| {
            let screen = |name: &str, y: i64| {
                serde_json::json!({"name": name, "focused": name == focused, "x": 0, "y": y,
                    "width": 1920, "height": 1080, "scale": 1.0, "transform": 0})
            };
            serde_json::json!([screen("A", 0), screen("B", -1080), screen("C", 1080)]).to_string()
        };
        for (focused, height) in [("A", 32), ("B", 42), ("C", 32)] {
            let folder = tempfile::tempdir().unwrap();
            let listener = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
            let monitors = monitors(focused);
            thread::spawn(move || {
                for mut stream in listener.incoming().map_while(Result::ok) {
                    let mut buffer = [0; 99];
                    let count = stream.read(&mut buffer).unwrap();
                    let is_layers = &buffer[..count] == b"j/layers";
                    let reply = if is_layers { layers } else { &monitors };
                    stream.write_all(reply.as_bytes()).unwrap();
                }
            });
            let hypr = Hypr::at(folder.path().to_owned());
            let (screen, found) = hypr.place();
            assert_eq!(found, height, "{focused}");
            assert_eq!(screen.unwrap().name, focused);
        }
    }

    #[test]
    fn bar_height_without_hyprland_is_29() {
        assert_eq!(Hypr::at("/nonexistent".into()).place(), (None, 29));
    }

    #[test]
    fn lists_mice() {
        let (_folder, hypr, asked) =
            answer(r#"{"mice":[{"name":"a"},{"name":"b"}],"keyboards":[]}"#);
        assert_eq!(hypr.mice().unwrap(), ["a", "b"]);
        assert_eq!(asked.join().unwrap(), "j/devices");
    }
}
