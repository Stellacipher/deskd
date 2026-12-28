//! `config.toml`: the settings that belong to no menu.

use std::path::PathBuf;

use serde::{Deserialize, Deserializer, de::Error};

use crate::config::{self, ConfigError};
use crate::paths::Paths;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub weather: Weather,
    pub bar: Bar,
    pub apps: Apps,
}

/// The programs that menus open.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Apps {
    /// What comes before a command to run it in a terminal.
    pub terminal: Command,
    /// What Apps in the control panel starts.
    pub launcher: Command,
}

impl Default for Apps {
    fn default() -> Self {
        let combi = [
            "-show",
            "combi",
            "-combi-modes",
            "drun#run",
            "-modes",
            "combi",
        ];
        Self {
            terminal: Command::new(&["alacritty", "-e"]),
            launcher: Command::new(&[&["rofi"][..], &combi].concat()),
        }
    }
}

impl Apps {
    /// The words that run a command in the terminal.
    pub fn terminal(&self, command: &[&str]) -> Vec<String> {
        let mut words = self.terminal.0.clone();
        words.extend(command.iter().map(|word| (*word).to_owned()));
        words
    }
}

/// A program with its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Command(Vec<String>);

impl Command {
    fn new(words: &[&str]) -> Self {
        Self(words.iter().map(|word| (*word).to_owned()).collect())
    }

    pub fn words(&self) -> &[String] {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let words = Vec::<String>::deserialize(deserializer)?;
        if words.first().is_none_or(String::is_empty) {
            return Err(D::Error::custom("a program is missing"));
        }
        Ok(Self(words))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    /// Whether the pointer at the top edge shows the bar over a fullscreen window.
    pub over_fullscreen: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            over_fullscreen: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Weather {
    /// A place wttr.in knows, such as a city or an airport code. Empty: it guesses
    /// from the IP address.
    pub location: String,
}

impl Settings {
    pub fn file(paths: &Paths) -> PathBuf {
        paths.config.join("config.toml")
    }

    pub fn load(paths: &Paths) -> Result<Self, ConfigError> {
        config::load(&Self::file(paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(text: &str) -> Result<Apps, toml::de::Error> {
        toml::from_str::<Settings>(text).map(|settings| settings.apps)
    }

    #[test]
    fn apps_can_be_others() {
        let usual = apps("").unwrap();
        assert_eq!(
            usual.terminal(&["less", "a b"]),
            ["alacritty", "-e", "less", "a b"]
        );
        assert_eq!(usual.launcher.words()[0], "rofi");
        let mine = "[apps]\nterminal = [\"kitty\"]\nlauncher = [\"fuzzel\"]\n";
        let mine = apps(mine).unwrap();
        assert_eq!(mine.terminal(&["less", "a b"]), ["kitty", "less", "a b"]);
        assert_eq!(mine.launcher.words(), ["fuzzel"]);
    }

    #[test]
    fn an_app_needs_a_name() {
        for text in [
            "terminal = []",
            "launcher = [\"\"]",
            "launcher = \"fuzzel\"",
        ] {
            assert!(apps(&format!("[apps]\n{text}\n")).is_err(), "{text}");
        }
    }
}
