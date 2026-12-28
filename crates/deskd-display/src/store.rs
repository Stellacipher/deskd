//! Saves the rules, and hands them to Hyprland.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use deskd_core::config::{self, Change, ConfigError};
use deskd_core::hypr::{EvalError, Hypr};
use deskd_core::paths::Paths;

use crate::rule::{Rule, Rules, lua, parse_old, render};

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
        self.paths.config.join("display.toml")
    }

    /// The file that monitors.lua reads.
    fn state(&self) -> PathBuf {
        self.paths.state.join("hypr/monitors.conf")
    }

    pub fn load(&self) -> Result<Rules, ConfigError> {
        config::load(&self.toml())
    }

    /// Save the rule of a display that already follows it, or forget its rule.
    pub fn save(&self, key: &str, rule: Option<&Rule>) -> Result<()> {
        let mut rules = self.load()?;
        let file = self.toml();
        match rule {
            Some(rule) => {
                rules.insert(key.to_owned(), rule.clone());
                // First, so that deskd doesn't apply the change once more.
                self.write_state(&rules)?;
                config::edit_table(&file, &[key], changes(rule))?;
            }
            None => {
                rules.remove(key);
                self.write_state(&rules)?;
                config::edit_table(&file, &[], vec![(key, Change::Remove)])?;
            }
        }
        Ok(())
    }

    fn write_state(&self, rules: &Rules) -> Result<()> {
        let path = self.state();
        config::write_atomic(&path, &render(rules)).with_context(|| path.display().to_string())
    }

    /// Apply what was changed in the TOML itself.
    pub fn sync(&self, rules: &Rules) -> Result<()> {
        let known = match fs::read_to_string(self.state()) {
            Ok(text) => parse_old(&text),
            Err(_) if rules.is_empty() => return Ok(()),
            Err(_) => Rules::new(),
        };
        if known == *rules {
            return Ok(());
        }
        self.write_state(rules)?;
        let Some(hypr) = &self.hypr else {
            return Ok(());
        };
        let default = Rule::default();
        let gone = known.keys().filter(|key| !rules.contains_key(*key));
        let gone = gone.map(|key| (key, &default));
        let changed = rules
            .iter()
            .filter(|(key, rule)| known.get(*key) != Some(rule));
        for (key, rule) in gone.chain(changed) {
            match hypr.eval(&lua(key, rule, false)) {
                // Without an answer the rules still count from its next start.
                Ok(()) | Err(EvalError::Unreachable(_)) => {}
                Err(error) => return Err(error).with_context(|| key.clone()),
            }
        }
        Ok(())
    }
}

/// Take over the Python menu's rules. Returns whether there were any to take.
pub fn import(paths: &Paths) -> Result<bool> {
    let old = paths.user_config.join("hypr/monitors.conf");
    let store = Store::new(paths.clone(), None);
    if store.toml().exists() || !old.exists() {
        return Ok(false);
    }
    let text = fs::read(&old).with_context(|| old.display().to_string())?;
    let rules = parse_old(&String::from_utf8_lossy(&text));
    for (key, rule) in &rules {
        store.save(key, Some(rule))?;
    }
    Ok(!rules.is_empty())
}

/// What to write for a rule. Defaults are left out.
fn changes(rule: &Rule) -> Vec<(&'static str, Change)> {
    let default = Rule::default();
    let set = |is_default: bool, value: config::Value| {
        if is_default {
            Change::Remove
        } else {
            Change::Set(value)
        }
    };
    vec![
        (
            "mode",
            // Always, so that the display has a table even if the rest is as usual.
            Change::Set(rule.mode.to_string().into()),
        ),
        (
            "position",
            set(
                rule.position == default.position,
                rule.position.value().into(),
            ),
        ),
        (
            "scale",
            set(rule.scale == default.scale, f64::from(rule.scale).into()),
        ),
        (
            "rotation",
            set(
                rule.rotation == default.rotation,
                rule.rotation.value().into(),
            ),
        ),
        ("vrr", set(rule.vrr == default.vrr, rule.vrr.value().into())),
        (
            "mirror",
            set(rule.mirror.is_empty(), rule.mirror.as_str().into()),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "desc:Dell Inc. U27\t2560x1440@59.95\tauto-left\t1.25\t1\t2\teDP-1\n";

    fn store() -> (tempfile::TempDir, Paths, Store) {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().to_owned();
        let paths = Paths {
            config: home.join(".config/deskd"),
            state: home.join("state/deskd"),
            cache: home.join(".cache"),
            user_config: home.join(".config"),
            root: home.join("root"),
            home,
        };
        let store = Store::new(paths.clone(), None);
        (folder, paths, store)
    }

    #[test]
    fn saves_and_forgets_one_display() {
        let (_folder, _, store) = store();
        // The dots in names don't make tables in tables.
        let dell = parse_old(OLD).remove("desc:Dell Inc. U27").unwrap();
        config::write_atomic(&store.toml(), "# mine\n[DP-1]\nscale = 2.0 # big\n").unwrap();
        store.save("desc:Dell Inc. U27", Some(&dell)).unwrap();
        let rules = store.load().unwrap();
        assert_eq!(rules["desc:Dell Inc. U27"], dell);
        assert_eq!(rules["DP-1"].scale.to_string(), "2");
        let state = fs::read_to_string(store.state()).unwrap();
        assert_eq!(parse_old(&state), rules);

        store.save("desc:Dell Inc. U27", None).unwrap();
        let text = fs::read_to_string(store.toml()).unwrap();
        assert_eq!(text, "# mine\n[DP-1]\nscale = 2.0 # big\n");
        let state = fs::read_to_string(store.state()).unwrap();
        assert_eq!(parse_old(&state).len(), 1);
    }

    #[test]
    fn a_mistake_in_the_file_changes_nothing() {
        let (_folder, _, store) = store();
        config::write_atomic(&store.toml(), "[DP-1]\nscale = \"x\"\n").unwrap();
        assert!(store.save("DP-2", Some(&Rule::default())).is_err());
        assert!(!store.state().exists());
    }

    #[test]
    fn imports_once() {
        let (_folder, paths, store) = store();
        assert!(!import(&paths).unwrap());
        let old = paths.user_config.join("hypr/monitors.conf");
        config::write_atomic(&old, OLD).unwrap();
        assert!(import(&paths).unwrap());
        assert_eq!(store.load().unwrap(), parse_old(OLD));
        assert!(!import(&paths).unwrap());
    }
}
