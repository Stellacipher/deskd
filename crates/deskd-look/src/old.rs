//! Takes over the settings of the scripts and popups that came before.

use std::fs;

use anyhow::{Context, Result};
use deskd_core::config::{self, Change};
use deskd_core::look::{Animation, Look};
use deskd_core::paths::Paths;

use crate::files::shorten;
use crate::theme;

/// How a copy starts that deskd once wrote for the old menus. It isn't the user's choice,
/// so it isn't imported.
const WRITTEN_BY_DESKD: &str = "# Written by deskd";

/// Import what isn't in the TOML files yet. Returns what was imported.
pub fn import(paths: &Paths) -> Result<Vec<&'static str>> {
    let mut imported = Vec::new();
    let list = paths.user_config.join("hypr/themes/list");
    if !theme::file(paths).exists() && list.exists() {
        let text = fs::read_to_string(&list).with_context(|| list.display().to_string())?;
        config::write_atomic(&theme::file(paths), &themes(&text))?;
        imported.push("Themes");
    }
    let look = Look::load(paths)?;
    let mut changes = Vec::new();
    if look.theme.is_none()
        && let Some(name) = theme::current(paths)
    {
        changes.push((String::new(), "theme", Change::Set(name.into())));
    }
    let old = paths.user_config.join("waybar/appearance.conf");
    if look.text == Look::default().text
        && look.menus == Look::default().menus
        && let Ok(text) = fs::read_to_string(old)
        && !text.starts_with(WRITTEN_BY_DESKD)
    {
        changes.extend(text.lines().filter_map(appearance));
    }
    if look.wallpapers.is_empty() {
        changes.extend(wallpapers(paths));
    }
    if !changes.is_empty() {
        let changes: Vec<_> = changes
            .iter()
            .map(|(table, key, change)| {
                let Change::Set(value) = change else {
                    unreachable!("only sets")
                };
                (table.as_str(), *key, Change::Set(value.clone()))
            })
            .collect();
        config::edit(&Look::file(paths), &changes)?;
        Look::load(paths)?;
        imported.push("Theme, wallpapers and appearance");
    }
    Ok(imported)
}

type Setting = (String, &'static str, Change);

/// Turn "name|palette|mode|label|Zed theme" lines into themes.toml.
fn themes(list: &str) -> String {
    let mut text = "# Each theme has waybar/colors-NAME.css and hypr/themes/NAME.lua.\n\
                    # palette: the name of its files for Alacritty and rofi, if another.\n"
        .to_owned();
    for line in list.lines().filter(|line| !line.starts_with('#')) {
        let [name, palette, mode, label, zed] = line.split('|').collect::<Vec<_>>()[..] else {
            continue;
        };
        let value = |text: &str| toml_text(text);
        text += &format!(
            "\n[{name}]\nlabel = {}\nmode = {}\n",
            value(label),
            value(mode)
        );
        if palette != name {
            text += &format!("palette = {}\n", value(palette));
        }
        text += &format!("zed = {}\n", value(zed));
    }
    text
}

fn toml_text(text: &str) -> String {
    let value: deskd_core::config::Value = text.into();
    value.to_string()
}

/// Turn a "name<Tab>number" line into a setting, unless it holds the default.
fn appearance(line: &str) -> Option<Setting> {
    let (name, number) = line.split_once('\t')?;
    let number: i64 = number.parse().ok()?;
    let within = |range: std::ops::RangeInclusive<i64>| range.contains(&number);
    let (table, key) = match name {
        "text_size" if within(12..=22) => ("text", "size"),
        "row_spacing" if within(2..=16) => ("menus", "row_spacing"),
        "corners" if within(0..=30) => ("menus", "corners"),
        "opacity" if within(50..=100) => ("menus", "opacity"),
        "animation" => {
            let same = |animation: &Animation| animation.milliseconds() == number as u32;
            let animation = Animation::ALL.into_iter().find(same)?;
            let value = Change::Set(animation.name().into());
            return Some(("menus".into(), "animation", value));
        }
        _ => return None,
    };
    Some((table.into(), key, Change::Set(number.into())))
}

/// Links named THEME.desktop and THEME.lockscreen.
fn wallpapers(paths: &Paths) -> Vec<Setting> {
    let folder = paths.state.with_file_name("wallpaper");
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let (Some((theme, target)), Ok(image)) = (
            name.to_str().and_then(|name| name.rsplit_once('.')),
            fs::read_link(entry.path()),
        ) else {
            continue;
        };
        let key = match target {
            "desktop" => "desktop",
            "lockscreen" => "lockscreen",
            _ => continue,
        };
        if let Some(image) = shorten(paths, &image).to_str() {
            let value = Change::Set(image.into());
            found.push((format!("wallpapers.{theme}"), key, value));
        }
    }
    found.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::link;
    use crate::wallpaper::tests::home;

    #[test]
    fn takes_everything_once() {
        let (_folder, paths) = home();
        let write = |path: &str, text: &str| {
            config::write_atomic(&paths.user_config.join(path), text).unwrap();
        };
        write(
            "hypr/themes/list",
            "# name|...\nnord|nord|dark|Nord|Nord Dark\nx|y|light|Rosé \"X\"|X\n",
        );
        write(
            "waybar/appearance.conf",
            "# Written\ntext_size\t20\nanimation\t0\nopacity\t7\ncorners\tx\n",
        );
        let state = paths.home.join(".local/state/wallpaper");
        link(
            &paths.home.join("Pictures/a.png"),
            &state.join("nord.desktop"),
        )
        .unwrap();
        link("/other/b.png".as_ref(), &state.join("x.lockscreen")).unwrap();
        assert_eq!(import(&paths).unwrap().len(), 2);
        assert_eq!(
            fs::read_to_string(Look::file(&paths)).unwrap(),
            "theme = \"nord\"\n\n[text]\nsize = 20\n\n[menus]\nanimation = \"off\"\n\n\
             [wallpapers.nord]\ndesktop = \"~/Pictures/a.png\"\n\n\
             [wallpapers.x]\nlockscreen = \"/other/b.png\"\n"
        );
        let themes = theme::themes(&paths).unwrap();
        assert_eq!(themes["nord"].palette, None);
        assert_eq!(themes["x"].palette.as_deref(), Some("y"));
        assert_eq!(themes["x"].label, "Rosé \"X\"");
        assert!(import(&paths).unwrap().is_empty());
    }

    #[test]
    fn leaves_the_copy_that_deskd_writes() {
        let (_folder, paths) = home();
        let old = paths.user_config.join("waybar/appearance.conf");
        let text = format!("{WRITTEN_BY_DESKD} for the Python popups.\ntext_size\t20\n");
        config::write_atomic(&old, &text).unwrap();
        // The theme in use is still taken over.
        import(&paths).unwrap();
        let look = fs::read_to_string(Look::file(&paths)).unwrap();
        assert_eq!(look, "theme = \"nord\"\n");
    }
}
