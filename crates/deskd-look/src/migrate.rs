//! Brings settings files of an older deskd up to date.

use std::fs;

use anyhow::{Context, Result, bail};
use deskd_core::config::{self, Change, TableChange};
use deskd_core::paths::Paths;
use toml_edit::{DocumentMut, Item, Table, TableLike};

use crate::theme;

/// `zed` and `palette` were keys of their own when deskd still did what is now up to hooks.
/// Moves them into `extra`. Returns whether there were any.
pub fn migrate(paths: &Paths) -> Result<bool> {
    let file = theme::file(paths);
    // Reading the themes tells about a missing or broken file.
    let Ok(mut document) = fs::read_to_string(&file)
        .unwrap_or_default()
        .parse::<DocumentMut>()
    else {
        return Ok(false);
    };
    let mut has_moved = false;
    let mut unused: Vec<TableChange> = Vec::new();
    for (name, theme) in document.iter_mut() {
        let Some(theme) = theme.as_table_like_mut() else {
            continue;
        };
        for key in ["palette", "zed"] {
            if theme.get(key).and_then(Item::as_value).is_none() {
                continue;
            }
            let extra = theme.get("extra").and_then(Item::as_table_like);
            // Capitals don't make another variable.
            let is_same = |(other, _): (&str, _)| key.eq_ignore_ascii_case(other);
            if extra.is_some_and(|extra| extra.iter().any(is_same)) {
                unused.push((vec![name.get().to_owned()], key.to_owned(), Change::Remove));
            } else {
                move_key(theme, key).with_context(|| format!("{name} in themes.toml"))?;
                has_moved = true;
            }
        }
    }
    if has_moved {
        config::write_atomic(&file, &document.to_string())
            .with_context(|| file.display().to_string())?;
    }
    if !unused.is_empty() {
        config::edit_tables(&file, unused)?; // keeps the comments above
        has_moved = true;
    }
    Ok(has_moved)
}

/// Move a key into the table `extra` next to it, with the comments above and behind it.
fn move_key(theme: &mut dyn TableLike, key: &str) -> Result<()> {
    let above = theme.key(key).map(|key| key.leaf_decor().clone());
    let new = || {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    };
    let extra = theme.entry("extra").or_insert_with(new);
    if !extra.is_table_like() {
        bail!("extra should be a table");
    }
    let Some(value) = theme.remove(key) else {
        return Ok(());
    };
    let extra = theme.get_mut("extra").context("extra is missing")?;
    let is_inline = extra.is_inline_table(); // which has no room for comments
    let extra = extra
        .as_table_like_mut()
        .context("extra should be a table")?;
    extra.insert(key, value);
    if let (true, Some(above), Some(mut key)) = (!is_inline, above, extra.key_mut(key)) {
        *key.leaf_decor_mut() = above;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::files::link;
    use crate::wallpaper::tests::home;

    #[test]
    fn old_keys_move_to_extra() {
        let (_folder, paths) = home();
        let file = theme::file(&paths);
        let text = "# mine\n[a]\nlabel = \"A\"\nmode = \"dark\"\nzed = \"X\" # why\n\
                    palette = \"p\"\n\n[b]\nlabel = \"B\"\nmode = \"dark\"\nzed = \"old\"\n\
                    [b.extra]\nzed = \"new\"\n";
        config::write_atomic(&file, text).unwrap();
        assert!(migrate(&paths).unwrap());
        let themes = theme::themes(&paths).unwrap();
        assert_eq!(themes["a"].extra["zed"], "X");
        assert_eq!(themes["a"].extra["palette"], "p");
        assert_eq!(themes["b"].extra["zed"], "new");
        let moved = fs::read_to_string(&file).unwrap();
        assert!(moved.contains("zed = \"X\" # why\n"), "{moved}");
        assert!(moved.starts_with("# mine\n[a]\n"), "{moved}");
        assert!(moved.find("[a.extra]") < moved.find("[b]"), "{moved}");
        assert!(!migrate(&paths).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), moved);
    }

    #[test]
    fn comments_above_old_keys_move_along() {
        let (_folder, paths) = home();
        let file = theme::file(&paths);
        let text = "[a]\nlabel = \"A\"\n# the mode\nmode = \"dark\"\n# the zed one\nzed = \"X\"\n";
        config::write_atomic(&file, text).unwrap();
        assert!(migrate(&paths).unwrap());
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "[a]\nlabel = \"A\"\n# the mode\nmode = \"dark\"\n\n\
             [a.extra]\n# the zed one\nzed = \"X\"\n"
        );
    }

    #[test]
    fn capitals_do_not_make_another_key() {
        let (_folder, paths) = home();
        let file = theme::file(&paths);
        let text = "[a]\nlabel = \"A\"\nmode = \"dark\"\n# old\nzed = \"X\"\n\
                    [a.extra]\nZed = \"Y\"\n";
        config::write_atomic(&file, text).unwrap();
        assert!(migrate(&paths).unwrap());
        let themes = theme::themes(&paths).unwrap();
        assert_eq!(themes["a"].extra["Zed"], "Y");
        assert_eq!(themes["a"].extra.len(), 1);
        assert!(fs::read_to_string(&file).unwrap().contains("# old\n"));
    }

    #[test]
    fn old_keys_move_in_every_layout() {
        for text in [
            "a = { label = \"A\", mode = \"dark\", zed = \"X\" }\n",
            "[a]\nlabel = \"A\"\nmode = \"dark\"\nzed = \"X\"\nextra = { b = \"c\" }\n",
            "a.label = \"A\"\na.mode = \"dark\"\na.zed = \"X\"\n",
        ] {
            let (_folder, paths) = home();
            config::write_atomic(&theme::file(&paths), text).unwrap();
            assert!(migrate(&paths).unwrap());
            let themes = theme::themes(&paths).unwrap();
            assert_eq!(themes["a"].extra["zed"], "X", "{text}");
        }
    }

    #[test]
    fn a_linked_list_stays_a_link() {
        let (_folder, paths) = home();
        let real = paths.home.join("dotfiles/themes.toml");
        let text = "[a]\nlabel = \"A\"\nmode = \"dark\"\nzed = \"X\"\n";
        config::write_atomic(&real, text).unwrap();
        link(&real, &theme::file(&paths)).unwrap();
        assert!(migrate(&paths).unwrap());
        assert_eq!(fs::read_link(theme::file(&paths)).unwrap(), real);
        assert!(fs::read_to_string(real).unwrap().contains("[a.extra]"));
    }

    #[test]
    fn what_cannot_be_moved_stays_as_it_is() {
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
            let moved = migrate(&paths);
            allow(0o755);
            assert!(!moved.unwrap_or(false), "{text}");
            assert_eq!(fs::read_to_string(theme::file(&paths)).unwrap(), text);
            // `deskd config check` tells about it.
            assert!(theme::themes(&paths).is_err());
        }
    }
}
