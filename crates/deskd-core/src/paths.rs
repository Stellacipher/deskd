//! Where deskd keeps its files.

use std::env;
use std::path::PathBuf;

use anyhow::Context;

/// Passed around instead of looked up, so that tests can use a temporary folder.
#[derive(Clone, Debug)]
pub struct Paths {
    pub home: PathBuf,
    /// deskd's settings, `~/.config/deskd`.
    pub config: PathBuf,
    /// What deskd writes for itself and Hyprland, `~/.local/state/deskd`.
    pub state: PathBuf,
    /// Everyone's copies of downloads, `~/.cache`.
    pub cache: PathBuf,
    /// Everyone's settings, `~/.config`.
    pub user_config: PathBuf,
    /// Where /sys, /proc and /run are. Tests of whole commands set it with `DESKD_ROOT`.
    pub root: PathBuf,
}

impl Paths {
    pub fn from_env() -> anyhow::Result<Self> {
        let home = PathBuf::from(env::var_os("HOME").context("HOME is not set")?);
        // The XDG rules say to ignore relative paths.
        let folder = |name: &str, default: &str| {
            env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(default))
        };
        let user_config = folder("XDG_CONFIG_HOME", ".config");
        Ok(Self {
            config: user_config.join("deskd"),
            state: folder("XDG_STATE_HOME", ".local/state").join("deskd"),
            cache: folder("XDG_CACHE_HOME", ".cache"),
            user_config,
            root: folder("DESKD_ROOT", "/"),
            home,
        })
    }
}
