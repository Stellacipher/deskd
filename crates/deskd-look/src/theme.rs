//! The theme of the desktop: Hyprland, Waybar and light or dark. Other apps follow it
//! through the user's hooks.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use deskd_core::command::run;
use deskd_core::config::{self, Change, ConfigError};
use deskd_core::hypr::Hypr;
use deskd_core::look::Look;
use deskd_core::paths::Paths;
use serde::Deserialize;

use crate::files::link;
use crate::hooks;
use crate::wallpaper;

/// One of the tables in themes.toml. Its name is part of the names of its files.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub label: String,
    pub mode: Mode,
    /// What the user's hooks get to know about it.
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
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
    for (name, theme) in &themes {
        if let Some(problem) = odd_extra(theme) {
            return Err(ConfigError {
                file: file(paths),
                line: None,
                message: format!("in {name}.extra, {problem}"),
            });
        }
    }
    Ok(themes)
}

/// Why a key can't be the name of a variable.
fn odd_extra(theme: &Theme) -> Option<String> {
    let mut seen = BTreeSet::new();
    theme.extra.keys().find_map(|key| {
        if key.is_empty() || key.contains(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            Some(format!("\"{key}\" may only have letters, digits and _"))
        } else if !seen.insert(key.to_ascii_uppercase()) {
            Some(format!("\"{key}\" is there twice, as capitals don't count"))
        } else {
            None
        }
    })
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
    let in_config = |path: &str| paths.user_config.join(path);
    for file in [
        format!("waybar/colors-{name}.css"),
        format!("hypr/themes/{name}.lua"),
    ] {
        let file = in_config(&file);
        if !file.is_file() {
            bail!("{} is missing", file.display());
        }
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

    // Last, as hooks can restart programs that read what has changed here.
    let hooked = run_hooks(paths, name, theme);
    let reloaded = match reloaded {
        Some(Err(error)) => Err(anyhow!("Hyprland didn't reload: {error}")),
        Some(Ok(reply)) if reply.trim() != "ok" => {
            Err(anyhow!("Hyprland didn't reload: {}", reply.trim()))
        }
        _ => Ok(()),
    };
    let problems: Vec<String> = [restored, reloaded, hooked]
        .into_iter()
        .filter_map(|result| result.err().map(|error| format!("{error:#}")))
        .collect();
    if !problems.is_empty() {
        bail!("{}", problems.join("; "));
    }
    Ok(())
}

/// The menu, the command and an edit of look.toml can switch at the same time. One waits
/// for the other here, and the hooks of a theme that isn't in use any more don't run.
fn run_hooks(paths: &Paths, name: &str, theme: &Theme) -> Result<()> {
    let folder = paths.config.join("hooks/theme.d");
    fs::create_dir_all(&paths.state)?;
    let lock = File::create(paths.state.join("theme-hooks.lock"))?;
    lock.lock().context("the lock for hooks")?; // until this returns
    let is_wanted = || current(paths).as_deref() == Some(name);
    hooks::run(&folder, &variables(name, theme), hooks::LIMIT, is_wanted)
}

/// What hooks get to know.
fn variables(name: &str, theme: &Theme) -> Vec<(String, String)> {
    let extra = theme.extra.iter().map(|(key, value)| {
        let key = format!("{}{}", hooks::EXTRA, key.to_ascii_uppercase());
        (key, value.clone())
    });
    let own = [
        ("DESKD_THEME".to_owned(), name.to_owned()),
        ("DESKD_MODE".to_owned(), theme.mode.name().to_owned()),
    ];
    own.into_iter().chain(extra).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::PoisonError;

    use super::*;
    use crate::hooks::tests::{ALONE, hook};
    use crate::wallpaper::tests::home;

    #[test]
    fn mistakes_in_the_list_are_named() {
        let (_folder, paths) = home();
        let write = |text: &str| config::write_atomic(&file(&paths), text).unwrap();
        write("[a]\nlabel = \"A\"\nmode = \"drak\"\n");
        assert_eq!(themes(&paths).unwrap_err().line, Some(3));
        write("[\"../x\"]\nlabel = \"A\"\nmode = \"dark\"\n");
        assert!(themes(&paths).unwrap_err().message.contains("../x"));
        // These become names of variables, in capitals.
        for (extra, key) in [("a-b = \"x\"", "a-b"), ("Zed = \"x\"\nzed = \"y\"", "zed")] {
            write(&format!(
                "[nord]\nlabel = \"N\"\nmode = \"dark\"\n[nord.extra]\n{extra}\n"
            ));
            let problem = themes(&paths).unwrap_err().message;
            assert!(
                problem.contains("nord") && problem.contains(key),
                "{problem}"
            );
        }
    }

    #[test]
    fn apps_end_up_with_the_last_of_two_switches() {
        let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let (_folder, paths) = home();
        let folder = paths.config.join("hooks/theme.d");
        fs::create_dir_all(&folder).unwrap();
        let out = paths.home.join("out");
        let out = out.display();
        let slow = format!("[ $DESKD_THEME = b ] || {{ echo >'{out}.started'; sleep 1; }}");
        hook(&folder, "1", &slow);
        hook(&folder, "2", &format!("echo $DESKD_THEME >>'{out}'"));
        let theme = Theme {
            label: "T".into(),
            mode: Mode::Dark,
            extra: BTreeMap::new(),
        };
        link(Path::new("colors-a.css"), &colors(&paths)).unwrap();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| run_hooks(&paths, "a", &theme));
            while !paths.home.join("out.started").exists() {
                assert!(!first.is_finished(), "the first hook didn't start");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            link(Path::new("colors-b.css"), &colors(&paths)).unwrap();
            run_hooks(&paths, "b", &theme).unwrap();
            first.join().unwrap().unwrap();
        });
        let themes = fs::read_to_string(paths.home.join("out")).unwrap();
        assert_eq!(themes, "b\n");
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
        let sheet = paths.user_config.join("waybar/colors-a.css");
        config::write_atomic(&sheet, "").unwrap();
        let problem = switch(&paths, None, "a").unwrap_err().to_string();
        assert!(
            problem.contains("hypr/themes/a.lua is missing"),
            "{problem}"
        );
        assert_eq!(current(&paths).as_deref(), Some("old"));
        assert!(!Look::file(&paths).exists());
    }
}
