//! `config.toml`: the settings that belong to no menu.

use std::path::PathBuf;

use serde::Deserialize;

use crate::config::{self, ConfigError};
use crate::paths::Paths;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub weather: Weather,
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
