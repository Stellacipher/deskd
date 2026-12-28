//! The theme of the desktop: Hyprland, Waybar, swaync, rofi, Alacritty, GTK and Zed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result, anyhow, bail};
use deskd_core::command::run;
use deskd_core::config::{self, Change, ConfigError};
use deskd_core::hypr::Hypr;
use deskd_core::look::Look;
use deskd_core::paths::Paths;
use serde::Deserialize;

use crate::files::link;
use crate::wallpaper;

/// One of the tables in themes.toml. Its name is part of the names of its files.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub label: String,
    pub mode: Mode,
    /// The name of Alacritty's and rofi's file, if that isn't the theme's.
    pub palette: Option<String>,
    /// What Zed calls it.
    pub zed: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

pub type Themes = BTreeMap<String, Theme>;

pub fn file(paths: &Paths) -> PathBuf {
    paths.config.join("themes.toml")
}

pub fn themes(paths: &Paths) -> Result<Themes, ConfigError> {
    let themes: Themes = config::load(&file(paths))?;
    // Names become parts of paths and of table names.
    let is_odd = |c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_';
    if let Some(name) = themes.keys().find(|name| name.contains(is_odd)) {
        return Err(ConfigError {
            file: file(paths),
            line: None,
            message: format!("the name \"{name}\" may only have letters, digits, - and _"),
        });
    }
    Ok(themes)
}

fn colors(paths: &Paths) -> PathBuf {
    paths.user_config.join("waybar/colors.css")
}

/// The name of the theme in use.
pub fn current(paths: &Paths) -> Option<String> {
    let target = fs::read_link(colors(paths)).ok()?;
    let name = target.file_name()?.to_str()?;
    let name = name.strip_prefix("colors-")?.strip_suffix(".css")?;
    Some(name.to_owned())
}

/// Use a theme, and note it in look.toml.
pub fn switch(paths: &Paths, hypr: Option<&Hypr>, name: &str) -> Result<()> {
    let themes = themes(paths)?;
    let Some(theme) = themes.get(name) else {
        let names: Vec<&str> = themes.keys().map(String::as_str).collect();
        bail!("no theme \"{name}\"; the themes are: {}", names.join(", "));
    };
    let palette = theme.palette.as_deref().unwrap_or(name);
    let in_config = |path: &str| paths.user_config.join(path);
    let terminal = in_config(&format!("alacritty/{palette}.toml"));
    let terminal = fs::read_to_string(&terminal).with_context(|| terminal.display().to_string())?;
    let sheet = in_config(&format!("waybar/colors-{name}.css"));
    if !sheet.is_file() {
        bail!("{} is missing", sheet.display());
    }

    let look = config::load::<Look>(&Look::file(paths))?;
    if look.theme.as_deref() != Some(name) {
        let change = ("", "theme", Change::Set(name.into()));
        config::edit(&Look::file(paths), &[change])?;
    }
    link(Path::new(&format!("colors-{name}.css")), &colors(paths))?;
    link(
        Path::new(&format!("themes/{name}.lua")),
        &in_config("hypr/theme.lua"),
    )?;
    link(
        Path::new(&format!("{palette}.rasi")),
        &in_config("rofi/theme.rasi"),
    )?;
    config::write_atomic(&in_config("alacritty/theme.toml"), &terminal)?;
    // gtk.css takes Waybar's colors, so only light or dark needs switching.
    link(
        Path::new(&format!("settings-{}.ini", theme.mode.name())),
        &in_config("gtk-3.0/settings.ini"),
    )?;
    if let Some(zed) = &theme.zed {
        set_zed_theme(&in_config("zed/settings.json"), zed).context("Zed's settings")?;
    }

    // From here on the programs are told. One that isn't there is no problem.
    let scheme = format!("prefer-{}", theme.mode.name());
    let _ = run(&[
        "gsettings",
        "set",
        "org.gnome.desktop.interface",
        "color-scheme",
        &scheme,
    ]);
    let restored = wallpaper::restore(paths, hypr, name, &look);
    let reloaded = hypr.map(|hypr| hypr.request("/reload"));
    let _ = run(&["pkill", "-USR2", "-x", "waybar"]);
    let _ = run(&["timeout", "2", "swaync-client", "-rs"]);
    // The file chooser of GTK 3 apps. More than 5 restarts in 10 seconds would leave it
    // stopped, so forget the earlier ones.
    let portal = "xdg-desktop-portal-gtk.service";
    let _ = run(&["systemctl", "--user", "reset-failed", portal]);
    let _ = run(&["systemctl", "--user", "restart", portal]);
    if run(&["pgrep", "-x", "nautilus"]).is_ok() {
        let _ = run(&["nautilus", "-q"]); // it reads the colors when it starts
    }
    restored?;
    match reloaded {
        Some(Err(error)) => Err(anyhow!("Hyprland didn't reload: {error}")),
        _ => Ok(()),
    }
}

/// Change the theme's name in Zed's settings, which have comments.
fn set_zed_theme(file: &Path, name: &str) -> io::Result<()> {
    let text = match fs::read_to_string(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        text => text?,
    };
    match with_zed_theme(&text, name) {
        Some(new) if new != text => config::write_atomic(file, &new),
        _ => Ok(()),
    }
}

fn with_zed_theme(text: &str, name: &str) -> Option<String> {
    const KEY: &str = "\"theme\"";
    let value = text.find(KEY)? + KEY.len();
    let rest = text[value..].trim_start().strip_prefix(':')?.trim_start();
    // A light and a dark theme that follow the system are left alone.
    let inside = rest.strip_prefix('"')?;
    let start = text.len() - inside.len();
    let end = start + inside.find('"')?;
    Some(format!("{}{name}{}", &text[..start], &text[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::tests::home;

    #[test]
    fn zed_keeps_everything_else() {
        let text = "{\n  // \"mine\"\n  \"theme\" : \"One Dark\",\n  \"x\": \"One Dark\"\n}";
        assert_eq!(
            with_zed_theme(text, "Nord").unwrap(),
            "{\n  // \"mine\"\n  \"theme\" : \"Nord\",\n  \"x\": \"One Dark\"\n}"
        );
        for other in ["{}", "{\"theme\": {\"light\": \"a\"}}", "{\"theme\": \"x"] {
            assert_eq!(with_zed_theme(other, "Nord"), None, "{other}");
        }
    }

    #[test]
    fn mistakes_in_the_list_are_named() {
        let (_folder, paths) = home();
        let write = |text: &str| config::write_atomic(&file(&paths), text).unwrap();
        write("[a]\nlabel = \"A\"\nmode = \"drak\"\n");
        assert_eq!(themes(&paths).unwrap_err().line, Some(3));
        write("[\"../x\"]\nlabel = \"A\"\nmode = \"dark\"\n");
        assert!(themes(&paths).unwrap_err().message.contains("../x"));
    }

    #[test]
    fn an_unknown_or_incomplete_theme_changes_nothing() {
        let (_folder, paths) = home();
        let list = "[a]\nlabel = \"A\"\nmode = \"dark\"\n";
        config::write_atomic(&file(&paths), list).unwrap();
        link(Path::new("colors-old.css"), &colors(&paths)).unwrap();
        let problem = switch(&paths, None, "b").unwrap_err().to_string();
        assert!(problem.contains("the themes are: a"), "{problem}");
        assert!(switch(&paths, None, "a").is_err());
        assert_eq!(current(&paths).as_deref(), Some("old"));
        assert!(!Look::file(&paths).exists());
    }
}
