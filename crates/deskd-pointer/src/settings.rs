//! Mouse and trackpad settings, without the menu.
//!
//! `pointer.toml` holds what was chosen. deskd writes a copy that `pointer.lua`
//! applies whenever Hyprland loads its config, so Hyprland doesn't need deskd.

use std::path::{Path, PathBuf};
use std::{fmt, fs, io};

use anyhow::{Context, anyhow};
use deskd_core::config::{self, Change, ConfigError};
use deskd_core::hypr::{EvalError, Hypr};
use deskd_core::paths::Paths;
use serde::Deserialize;

const HEADER: &str = "# Written by deskd from pointer.toml. Changes here are lost.\n";
const APPLY: &str =
    r#"package.loaded.pointer = nil; assert(require("pointer"), "settings rejected")"#;

pub const LOWEST: f64 = 0.1;
pub const HIGHEST: f64 = 10.0;

/// A speed or sensitivity from 0.1 to 10, where 1 is normal.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(try_from = "f64")]
pub struct Speed(f64);

impl TryFrom<f64> for Speed {
    type Error = String;

    fn try_from(value: f64) -> Result<Self, String> {
        if (LOWEST..=HIGHEST).contains(&value) {
            Ok(Self(value))
        } else {
            Err(format!(
                "{value} is not a number from {LOWEST} to {HIGHEST}"
            ))
        }
    }
}

impl fmt::Display for Speed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0) // 1.0, not 1
    }
}

impl Speed {
    pub fn get(self) -> f64 {
        self.0
    }

    /// Read a typed number, or a saved one.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        // Rust also reads "nan", "1e0" and "+1".
        if !text.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return None;
        }
        Self::try_from(text.parse::<f64>().ok()?).ok()
    }

    /// The next value up (1) or down (-1): finer steps for small values.
    pub fn step(self, by: i32) -> Self {
        let size = if self.0 < 2.0 || (self.0 == 2.0 && by < 0) {
            0.1
        } else {
            0.5
        };
        let next = self.0 + f64::from(by) * size;
        Self(((next * 100.0).round() / 100.0).clamp(LOWEST, HIGHEST))
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct PointerConfig {
    pub mouse: Mouse,
    pub trackpad: Trackpad,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Mouse {
    pub sensitivity: Speed,
    pub scroll: Speed,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Trackpad {
    pub sensitivity: Speed,
    pub scroll: Speed,
    pub natural_scroll: bool,
    pub tap_to_click: bool,
}

// Repeated in pointer.lua.
impl Default for Mouse {
    fn default() -> Self {
        Self {
            sensitivity: Speed(1.0),
            scroll: Speed(1.0),
        }
    }
}

impl Default for Trackpad {
    fn default() -> Self {
        Self {
            sensitivity: Speed(1.0),
            scroll: Speed(0.3),
            natural_scroll: false,
            tap_to_click: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Setting {
    Number(Speed),
    Switch(bool),
}

impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(speed) => speed.fmt(f),
            Self::Switch(on) => f.write_str(if *on { "on" } else { "off" }),
        }
    }
}

impl From<Setting> for toml_edit::Value {
    fn from(setting: Setting) -> Self {
        match setting {
            Setting::Number(speed) => speed.get().into(),
            Setting::Switch(on) => on.into(),
        }
    }
}

impl PointerConfig {
    /// Every setting: its name in pointer.lua, its table and key in the TOML, and its value.
    fn settings(&self) -> [(&'static str, &'static str, &'static str, Setting); 6] {
        use Setting::{Number, Switch};
        let (mouse, pad) = (&self.mouse, &self.trackpad);
        [
            (
                "mouse_sensitivity",
                "mouse",
                "sensitivity",
                Number(mouse.sensitivity),
            ),
            ("mouse_scroll", "mouse", "scroll", Number(mouse.scroll)),
            (
                "trackpad_sensitivity",
                "trackpad",
                "sensitivity",
                Number(pad.sensitivity),
            ),
            ("trackpad_scroll", "trackpad", "scroll", Number(pad.scroll)),
            (
                "natural_scroll",
                "trackpad",
                "natural_scroll",
                Switch(pad.natural_scroll),
            ),
            (
                "tap_to_click",
                "trackpad",
                "tap_to_click",
                Switch(pad.tap_to_click),
            ),
        ]
    }
}

/// The file that pointer.lua reads.
pub fn render(config: &PointerConfig, trackpads: &[String]) -> String {
    let mut text = HEADER.to_owned();
    for (name, _, _, value) in config.settings() {
        text += &format!("{name}\t{value}\n");
    }
    for name in trackpads {
        text += &format!("trackpad\t{name}\n");
    }
    text
}

/// Read what `render` or the Python menu wrote, skipping bad lines.
pub fn parse_old(text: &str) -> (PointerConfig, Vec<String>) {
    fn number(to: &mut Speed, text: &str) {
        *to = Speed::parse(text).unwrap_or(*to);
    }
    fn switch(to: &mut bool, text: &str) {
        match text {
            "on" => *to = true,
            "off" => *to = false,
            _ => {}
        }
    }
    let mut config = PointerConfig::default();
    let mut trackpads = Vec::new();
    for (name, value) in text.lines().filter_map(|line| line.split_once('\t')) {
        match name {
            "mouse_sensitivity" => number(&mut config.mouse.sensitivity, value),
            "mouse_scroll" => number(&mut config.mouse.scroll, value),
            "trackpad_sensitivity" => number(&mut config.trackpad.sensitivity, value),
            "trackpad_scroll" => number(&mut config.trackpad.scroll, value),
            "natural_scroll" => switch(&mut config.trackpad.natural_scroll, value),
            "tap_to_click" => switch(&mut config.trackpad.tap_to_click, value),
            "trackpad" if !value.is_empty() => trackpads.push(value.to_owned()),
            _ => {}
        }
    }
    (config, trackpads)
}

/// Loads, applies and saves the settings.
#[derive(Clone)]
pub struct Store {
    paths: Paths,
    hypr: Option<Hypr>,
}

impl Store {
    pub fn new(paths: Paths, hypr: Option<Hypr>) -> Self {
        Self { paths, hypr }
    }

    fn toml(&self) -> PathBuf {
        self.paths.config.join("pointer.toml")
    }

    fn state(&self) -> PathBuf {
        self.paths.state.join("hypr/pointer.conf")
    }

    pub fn load(&self) -> Result<PointerConfig, ConfigError> {
        config::load(&self.toml())
    }

    /// The trackpads seen so far, so they still have their speed when they return.
    pub fn known_trackpads(&self) -> Vec<String> {
        parse_old(&fs::read_to_string(self.state()).unwrap_or_default()).1
    }

    /// The settings Hyprland got last, if any.
    pub fn last_applied(&self) -> Option<PointerConfig> {
        Some(parse_old(&fs::read_to_string(self.state()).ok()?).0)
    }

    /// The trackpads connected now, by the names Hyprland uses.
    pub fn connected_trackpads(&self) -> Vec<String> {
        let mice = self.hypr.as_ref().and_then(|hypr| hypr.mice().ok());
        match_trackpads(
            &kernel_trackpads(&self.paths.root),
            &mice.unwrap_or_default(),
        )
    }

    /// Apply what changed in the TOML while deskd wasn't running.
    pub fn sync(&self, config: &PointerConfig, trackpads: &[String]) -> Result<(), String> {
        let applied = fs::read_to_string(self.state()).unwrap_or_default();
        if !self.toml().exists() || applied == render(config, trackpads) {
            return Ok(());
        }
        self.apply(config, trackpads)
    }

    /// Hand the settings to Hyprland. If it refuses them, the old ones return.
    pub fn apply(&self, config: &PointerConfig, trackpads: &[String]) -> Result<(), String> {
        self.replace_state(config, trackpads).map(|_| ())
    }

    /// Apply the settings, then save what changed.
    pub fn save(
        &self,
        old: &PointerConfig,
        new: &PointerConfig,
        trackpads: &[String],
    ) -> Result<(), String> {
        // A file with a mistake can't be changed safely, so find out first.
        self.load().map_err(|error| error.to_string())?;
        let before = self.replace_state(new, trackpads)?;
        config::edit(&self.toml(), &changes(old, new)).map_err(|error| {
            self.restore_state(before.as_deref());
            error.to_string()
        })
    }

    /// Take over the Python menu's settings. Returns whether there were any to take.
    pub fn import(&self) -> anyhow::Result<bool> {
        let path = self.paths.user_config.join("hypr/pointer.conf");
        if self.toml().exists() || !path.exists() {
            return Ok(false);
        }
        let text = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
        let (config, trackpads) = parse_old(&text);
        self.save(&PointerConfig::default(), &config, &trackpads)
            .map_err(|error| anyhow!(error))?;
        Ok(true)
    }

    /// Write the state file and apply it. Returns what it held before.
    fn replace_state(
        &self,
        config: &PointerConfig,
        trackpads: &[String],
    ) -> Result<Option<String>, String> {
        let path = self.state();
        let before = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(describe(&path, &error)),
        };
        config::write_atomic(&path, &render(config, trackpads))
            .map_err(|error| describe(&path, &error))?;
        match self.reload_hyprland() {
            Err(EvalError::Rejected(_)) => {
                self.restore_state(before.as_deref());
                Err("Hyprland rejected that setting".to_owned())
            }
            // Without an answer the settings still count from its next start.
            Ok(()) | Err(EvalError::Unreachable(_)) => Ok(before),
        }
    }

    fn restore_state(&self, before: Option<&str>) {
        // Whatever led here is reported. There is nothing better to do if this fails too.
        let _ = match before {
            Some(text) => config::write_atomic(&self.state(), text),
            None => fs::remove_file(self.state()),
        };
        let _ = self.reload_hyprland();
    }

    fn reload_hyprland(&self) -> Result<(), EvalError> {
        self.hypr.as_ref().map_or(Ok(()), |hypr| hypr.eval(APPLY))
    }
}

fn describe(path: &Path, error: &io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// What to change in the TOML. Values equal to their default leave it.
fn changes(old: &PointerConfig, new: &PointerConfig) -> Vec<(&'static str, &'static str, Change)> {
    let defaults = PointerConfig::default().settings();
    old.settings()
        .into_iter()
        .zip(new.settings())
        .zip(defaults)
        .filter(|((old, new), _)| old.3 != new.3)
        .map(|((_, (_, table, key, value)), default)| {
            let change = if value == default.3 {
                Change::Remove
            } else {
                Change::Set(value.into())
            };
            (table, key, change)
        })
        .collect()
}

/// Hyprland's names for the trackpads among its mice.
pub fn match_trackpads(kernel: &[String], mice: &[String]) -> Vec<String> {
    let kernel: Vec<String> = kernel.iter().map(|name| plain(name)).collect();
    let is_trackpad = |mouse: &str| {
        kernel
            .iter()
            .any(|name| match mouse.strip_prefix(name.as_str()) {
                Some("") => true,
                // Hyprland numbers devices that share a name.
                Some(rest) => rest.strip_prefix('-').is_some_and(|number| {
                    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
                }),
                None => false,
            })
    };
    mice.iter()
        .filter(|mouse| is_trackpad(&plain(mouse)))
        .cloned()
        .collect()
}

/// A device name in lower case, with everything but letters and digits as single dashes.
fn plain(name: &str) -> String {
    let mut plain = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            plain.push(c);
        } else if !plain.ends_with('-') {
            plain.push('-');
        }
    }
    plain
}

/// The names of the input devices that udev marks as touchpads.
fn kernel_trackpads(root: &Path) -> Vec<String> {
    let devices = fs::read_dir(root.join("sys/class/input"))
        .into_iter()
        .flatten()
        .flatten();
    devices
        .filter(|device| device.file_name().to_string_lossy().starts_with("event"))
        .filter_map(|device| {
            let number = fs::read_to_string(device.path().join("dev")).ok()?;
            let udev =
                fs::read_to_string(root.join(format!("run/udev/data/c{}", number.trim()))).ok()?;
            udev.lines()
                .any(|line| line == "E:ID_INPUT_TOUCHPAD=1")
                .then_some(())?;
            Some(
                fs::read_to_string(device.path().join("device/name"))
                    .ok()?
                    .trim()
                    .to_owned(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
