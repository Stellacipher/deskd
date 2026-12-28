//! `config.toml`: the settings that belong to no menu.

use std::path::PathBuf;

use serde::Deserialize;

use crate::config::{self, ConfigError};
use crate::paths::Paths;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub weather: Weather,
    pub bar: Bar,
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
