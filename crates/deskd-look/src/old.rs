//! Takes over the settings of the scripts and popups that came before.

use std::fs;

use anyhow::{Context, Result};
use deskd_core::config::{self, Change, TableChange};
use deskd_core::look::{Animation, Look};
use deskd_core::paths::Paths;
use toml_edit::{DocumentMut, Item};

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
    match move_to_extra(paths) {
        Ok(true) => imported.push("Themes"),
        Ok(false) => {}
        // The other settings don't depend on it, and reading the themes names the old keys.
        Err(error) => eprintln!("deskd: {error:#}"),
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

/// `zed` and `palette` were keys of their own when deskd still did what is now up to hooks.
fn move_to_extra(paths: &Paths) -> Result<bool> {
    let file = theme::file(paths);
    // Reading the themes tells about a missing or broken file.
    let Ok(document) = fs::read_to_string(&file)
        .unwrap_or_default()
        .parse::<DocumentMut>()
    else {
        return Ok(false);
    };
    let mut changes: Vec<TableChange> = Vec::new();
    for (name, theme) in document.iter() {
        let Some(theme) = theme.as_table_like() else {
            continue;
        };
        let extra = theme.get("extra").and_then(Item::as_table_like);
        for key in ["palette", "zed"] {
            let Some(value) = theme.get(key).and_then(Item::as_value) else {
                continue;
            };
            if extra.is_none_or(|extra| !extra.contains_key(key)) {
                let table = vec![name.to_owned(), "extra".to_owned()];
                changes.push((table, key.to_owned(), Change::Set(value.clone())));
            }
            changes.push((vec![name.to_owned()], key.to_owned(), Change::Remove));
        }
    }
    if changes.is_empty() {
        return Ok(false);
    }
    config::edit_tables(&file, changes)?;
    Ok(true)
}

type Setting = (String, &'static str, Change);

/// Turn "name|palette|mode|label|Zed theme" lines into themes.toml.
fn themes(list: &str) -> String {
    let mut text = "# Each theme has waybar/colors-NAME.css and hypr/themes/NAME.lua.\n\
                    # extra: for the scripts in hooks/theme.d.\n"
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
        text += &format!("[{name}.extra]\n");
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
    use std::os::unix::fs::PermissionsExt;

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
        assert_eq!(themes["nord"].extra.get("palette"), None);
        assert_eq!(themes["nord"].extra["zed"], "Nord Dark");
        assert_eq!(themes["x"].extra["palette"], "y");
        assert_eq!(themes["x"].label, "Rosé \"X\"");
        assert!(import(&paths).unwrap().is_empty());
    }

    #[test]
    fn old_keys_move_to_extra() {
        let (_folder, paths) = home();
        config::write_atomic(&Look::file(&paths), "theme = \"nord\"\n").unwrap();
        let file = theme::file(&paths);
        let text = "# mine\n[a]\nlabel = \"A\"\nmode = \"dark\"\nzed = \"X\" # why\n\
                    palette = \"p\"\n\n[b]\nlabel = \"B\"\nmode = \"dark\"\nzed = \"old\"\n\
                    [b.extra]\nzed = \"new\"\n";
        config::write_atomic(&file, text).unwrap();
        assert_eq!(import(&paths).unwrap(), ["Themes"]);
        let themes = theme::themes(&paths).unwrap();
        assert_eq!(themes["a"].extra["zed"], "X");
        assert_eq!(themes["a"].extra["palette"], "p");
        assert_eq!(themes["b"].extra["zed"], "new");
        let moved = fs::read_to_string(&file).unwrap();
        assert!(moved.contains("zed = \"X\" # why\n"), "{moved}");
        assert!(moved.starts_with("# mine\n[a]\n"), "{moved}");
        assert!(moved.find("[a.extra]") < moved.find("[b]"), "{moved}");
        assert!(import(&paths).unwrap().is_empty());
        assert_eq!(fs::read_to_string(&file).unwrap(), moved);
    }

    #[test]
    fn a_linked_list_stays_a_link() {
        let (_folder, paths) = home();
        let real = paths.home.join("dotfiles/themes.toml");
        let text = "[a]\nlabel = \"A\"\nmode = \"dark\"\nzed = \"X\"\n";
        config::write_atomic(&real, text).unwrap();
        link(&real, &theme::file(&paths)).unwrap();
        import(&paths).unwrap();
        assert_eq!(fs::read_link(theme::file(&paths)).unwrap(), real);
        assert!(fs::read_to_string(real).unwrap().contains("[a.extra]"));
    }

    #[test]
    fn a_mistake_in_the_themes_stops_no_other_import() {
        let theme = "[a]\nlabel = \"A\"\nmode = \"dark\"\nzed = \"X\"\n";
        let wrong = format!("{theme}extra = \"s\"\n");
        for (text, is_read_only) in [("[a", false), (wrong.as_str(), false), (theme, true)] {
            let (_folder, paths) = home();
            let real = paths.home.join("store/themes.toml");
            config::write_atomic(&real, text).unwrap();
            link(&real, &theme::file(&paths)).unwrap();
            let allow = |mode| {
                let mode = fs::Permissions::from_mode(mode);
                fs::set_permissions(real.parent().unwrap(), mode).unwrap();
            };
            if is_read_only {
                allow(0o555);
            }
            let old = paths.user_config.join("waybar/appearance.conf");
            config::write_atomic(&old, "text_size\t20\n").unwrap();
            let imported = import(&paths);
            allow(0o755);
            assert_eq!(imported.unwrap(), ["Theme, wallpapers and appearance"]);
            assert_eq!(Look::load(&paths).unwrap().text.size.get(), 20);
            assert_eq!(fs::read_to_string(theme::file(&paths)).unwrap(), text);
            // `deskd config check` tells about it.
            assert!(theme::themes(&paths).is_err());
        }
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
