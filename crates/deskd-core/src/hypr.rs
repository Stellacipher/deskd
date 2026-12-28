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

    /// The space Waybar takes at the top.
    pub fn bar_height(&self) -> i32 {
        self.query("layers")
            .ok()
            .and_then(|layers| bar_bottom(&layers))
            .unwrap_or(DEFAULT_BAR_HEIGHT)
    }
}

fn bar_bottom(layers: &Value) -> Option<i32> {
    let monitors = layers.as_object()?.values();
    let levels = monitors
        .filter_map(|monitor| monitor["levels"].as_object())
        .flat_map(|l| l.values());
    let bar = levels
        .filter_map(Value::as_array)
        .flatten()
        .find(|layer| layer["namespace"] == "waybar")?;
    i32::try_from(bar["y"].as_i64()? + bar["h"].as_i64()?).ok()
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
    fn bar_height_reads_waybar() {
        let (_folder, hypr, asked) = answer(
            r#"{"M":{"levels":{"2":[{"y":0,"h":9,"namespace":"other"}],"3":[{"y":2,"h":30,"namespace":"waybar"}]}}}"#,
        );
        assert_eq!(hypr.bar_height(), 32);
        assert_eq!(asked.join().unwrap(), "j/layers");
    }

    #[test]
    fn bar_height_without_hyprland_is_29() {
        assert_eq!(Hypr::at("/nonexistent".into()).bar_height(), 29);
    }

    #[test]
    fn lists_mice() {
        let (_folder, hypr, asked) =
            answer(r#"{"mice":[{"name":"a"},{"name":"b"}],"keyboards":[]}"#);
        assert_eq!(hypr.mice().unwrap(), ["a", "b"]);
        assert_eq!(asked.join().unwrap(), "j/devices");
    }
}
