//! Saves changes, and has Hyprland use them.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

use anyhow::{Context, Result, anyhow, bail};
use deskd_core::config::{self, Array, Change, ConfigError, TableChange};
use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use serde_json::Value;

use crate::binds::{Bind, CUSTOM, Changes, Mod, effective, parse, render};

/// How long Hyprland may take to use its new config.
const RELOAD_TIME: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Store {
    paths: Paths,
    hypr: Option<Hypr>,
    reload_time: Duration,
}

impl Store {
    pub fn new(paths: Paths, hypr: Option<Hypr>) -> Self {
        Self {
            paths,
            hypr,
            reload_time: RELOAD_TIME,
        }
    }

    fn toml(&self) -> PathBuf {
        self.paths.config.join("keybinds.toml")
    }

    /// The file that keybinds.lua reads.
    fn state(&self) -> PathBuf {
        self.paths.state.join("hypr/keybinds.conf")
    }

    pub fn load(&self) -> Result<Changes, ConfigError> {
        config::load(&self.toml())
    }

    /// Apply changes, then save them. If either fails, the old ones return.
    pub fn save(&self, changes: &Changes, declared: &[Bind]) -> Result<()> {
        // A file with a mistake can't be changed safely, so find out first.
        let old = self.load()?;
        let before = self.apply(changes, declared)?;
        let saved = config::edit_tables(&self.toml(), edits(&old, changes));
        if saved.is_err() {
            self.restore(before.as_deref());
        }
        Ok(saved?)
    }

    /// Apply what was changed in the TOML itself.
    pub fn sync(&self, changes: &Changes) -> Result<()> {
        let is_known = match fs::read_to_string(self.state()) {
            Ok(text) => parse(&text) == *changes,
            Err(_) => *changes == Changes::default(),
        };
        if is_known {
            return Ok(());
        }
        if self.hypr.is_none() {
            // They count from its next start.
            return self.write(&render(changes));
        }
        self.apply(changes, &declared().unwrap_or_default())
            .map(|_| ())
    }

    /// Hand changes to Hyprland, and undo that if it doesn't use them. Returns what its
    /// file held before.
    fn apply(&self, changes: &Changes, declared: &[Bind]) -> Result<Option<String>> {
        let hypr = self.hypr.as_ref().context("Hyprland isn't running")?;
        let path = self.state();
        let before = match fs::read_to_string(&path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).with_context(|| path.display().to_string()),
        };
        let known_errors = errors(hypr)?;
        self.write(&render(changes))?;
        let binds = effective(declared, changes);
        if let Err(problem) = self.reload(hypr, &binds, changes.mod_key, &known_errors) {
            self.restore(before.as_deref());
            return Err(problem);
        }
        Ok(before)
    }

    fn write(&self, text: &str) -> Result<()> {
        let path = self.state();
        config::write_atomic(&path, text).with_context(|| path.display().to_string())
    }

    fn restore(&self, before: Option<&str>) {
        // Whatever led here is reported. There is nothing better to do if this fails too.
        let _ = match before {
            Some(text) => self.write(text),
            None => fs::remove_file(self.state()).map_err(Into::into),
        };
        let _ = self.hypr.as_ref().map(reload_config);
    }

    /// Reload Hyprland's config and wait until it has these binds.
    fn reload(&self, hypr: &Hypr, binds: &[Bind], mod_key: Mod, known_errors: &str) -> Result<()> {
        reload_config(hypr)?;
        let start = Instant::now();
        let mut result = check_live(hypr, binds, mod_key);
        while result.is_err() && start.elapsed() < self.reload_time {
            thread::sleep(Duration::from_millis(50));
            result = check_live(hypr, binds, mod_key);
        }
        let errors = errors(hypr)?;
        if !errors.is_empty() && errors != known_errors {
            bail!(errors);
        }
        result
    }
}

fn reload_config(hypr: &Hypr) -> Result<()> {
    let reply = hypr.request("/reload config-only")?;
    if reply.trim() != "ok" {
        bail!("Hyprland did not reload");
    }
    Ok(())
}

fn errors(hypr: &Hypr) -> Result<String> {
    let reply = hypr.request("/configerrors");
    Ok(reply.context("Hyprland didn't answer")?.trim().to_owned())
}

/// Whether Hyprland has exactly these binds.
fn check_live(hypr: &Hypr, binds: &[Bind], mod_key: Mod) -> Result<()> {
    let loaded = hypr.query("binds").ok();
    let loaded = loaded.as_ref().and_then(Value::as_array);
    let loaded = loaded.context("Hyprland did not list its binds")?;
    let names: BTreeSet<&str> = binds.iter().map(|bind| bind.name.as_str()).collect();
    let live: BTreeSet<_> = loaded
        .iter()
        .filter_map(|bind| {
            let text = |field: &str| bind[field].as_str();
            let name = text("description").filter(|name| names.contains(name))?;
            let key = text("key")?.to_lowercase();
            let slot = (text("submap")?.to_owned(), bind["modmask"].as_u64()?, key);
            Some((slot, name))
        })
        .collect();
    let wanted: BTreeSet<_> = binds
        .iter()
        .filter(|bind| !bind.off)
        .map(|bind| (bind.slot(mod_key), bind.name.as_str()))
        .collect();
    match wanted.symmetric_difference(&live).next() {
        Some((_, name)) => Err(anyhow!("Not applied: {name}")),
        None => Ok(()),
    }
}

/// The binds declared in hyprland.lua, which keybinds.lua lists for this.
pub fn declared() -> Result<Vec<Bind>> {
    let folder = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?;
    let text = fs::read_to_string(PathBuf::from(folder).join("hypr-keybinds.json"))?;
    Ok(serde_json::from_str(&text)?)
}

/// Take over the Python menu's changes. Returns whether there were any to take.
pub fn import(paths: &Paths) -> Result<bool> {
    let old = paths.user_config.join("hypr/keybinds.conf");
    let store = Store::new(paths.clone(), None);
    if store.toml().exists() || !old.exists() {
        return Ok(false);
    }
    let text = fs::read(&old).with_context(|| old.display().to_string())?;
    let changes = parse(&String::from_utf8_lossy(&text));
    if changes == Changes::default() {
        return Ok(false);
    }
    // Hyprland has them already.
    store.write(&render(&changes))?;
    config::edit_tables(&store.toml(), edits(&Changes::default(), &changes))?;
    Ok(true)
}

/// What to change in the TOML.
fn edits(old: &Changes, new: &Changes) -> Vec<TableChange> {
    let mut edits: Vec<TableChange> = Vec::new();
    let mut edit = |names: &[&str], key: &str, change| {
        let names = names.iter().map(|name| name.to_string());
        edits.push((names.collect(), key.to_owned(), change));
    };
    if old.mod_key != new.mod_key {
        let change = match new.mod_key {
            Mod::Super => Change::Remove,
            other => Change::Set(other.keys().into()),
        };
        edit(&[], "mod", change);
    }
    if old.off != new.off {
        let off: Array = new.off.iter().map(String::as_str).collect();
        let change = if off.is_empty() {
            Change::Remove
        } else {
            Change::Set(off.into())
        };
        edit(&[], "off", change);
    }
    for id in old.keys.keys().filter(|id| !new.keys.contains_key(*id)) {
        edit(&["keys"], id, Change::Remove);
    }
    for (id, keys) in &new.keys {
        if old.keys.get(id) != Some(keys) {
            edit(&["keys"], id, Change::Set((&**keys).into()));
        }
    }
    for number in old.custom.keys() {
        if !new.custom.contains_key(number) {
            edit(&[CUSTOM], &number.0.to_string(), Change::Remove);
        }
    }
    for (number, custom) in &new.custom {
        if old.custom.get(number) != Some(custom) {
            let number = number.0.to_string();
            let fields: [(&str, &str); 3] = [
                ("keys", &custom.keys),
                ("name", &custom.name),
                ("command", &custom.command),
            ];
            for (field, text) in fields {
                edit(&[CUSTOM, &number], field, Change::Set(text.into()));
            }
        }
    }
    edits
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::*;
    use crate::binds::tests::{changes, declared};

    /// A Hyprland that loads the file with the changes.
    #[derive(Default)]
    struct Fake {
        /// What it says about its config, one after the other. The last one stays.
        errors: Vec<&'static str>,
        /// It doesn't use new changes.
        is_stuck: bool,
        reloads: usize,
        live: Changes,
    }

    impl Fake {
        fn answer(&mut self, request: &str, state: &PathBuf) -> String {
            match request {
                "/reload config-only" => {
                    self.reloads += 1;
                    if !self.is_stuck {
                        self.live = parse(&fs::read_to_string(state).unwrap_or_default());
                    }
                    "ok".into()
                }
                "/configerrors" if self.errors.len() > 1 => self.errors.remove(0).into(),
                "/configerrors" => self.errors.first().copied().unwrap_or_default().into(),
                "j/binds" => {
                    let binds = effective(&declared(), &self.live);
                    let binds = binds.iter().filter(|bind| !bind.off).map(|bind| {
                        let (submap, mask, key) = bind.slot(self.live.mod_key);
                        json!({"submap": submap, "modmask": mask, "key": key,
                               "description": bind.name})
                    });
                    let other = json!({"submap": "", "modmask": 0, "key": "F9", "description": ""});
                    json!(binds.chain([other]).collect::<Vec<_>>()).to_string()
                }
                other => panic!("{other}"),
            }
        }
    }

    fn store(fake: Fake) -> (tempfile::TempDir, Store, Arc<Mutex<Fake>>) {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().to_owned();
        let paths = Paths {
            config: home.join(".config/deskd"),
            state: home.join("state/deskd"),
            cache: home.join(".cache"),
            user_config: home.join(".config"),
            root: home.join("root"),
            home: home.clone(),
        };
        let listener = UnixListener::bind(home.join(".socket.sock")).unwrap();
        let store = Store {
            reload_time: Duration::ZERO,
            ..Store::new(paths, Some(Hypr::at(home)))
        };
        let fake = Arc::new(Mutex::new(fake));
        let (state, hyprland) = (store.state(), fake.clone());
        thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buffer = [0; 4096];
                let count = stream.read(&mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..count]).into_owned();
                let reply = hyprland.lock().unwrap().answer(&request, &state);
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (folder, store, fake)
    }

    const CHANGES: &str = "mod|ALT\nkeys|apps.term|MOD + T\noff|apps.files\n\
                           custom|custom.2|MOD + M|Music|play 'x'";

    #[test]
    fn saves() {
        // A mistake elsewhere in Hyprland's config doesn't matter.
        let (_folder, store, _) = store(Fake {
            errors: vec!["old problem"],
            ..Fake::default()
        });
        config::write_atomic(
            &store.toml(),
            "# mine\n[keys]\n\"x.y\" = \"MOD + Y\" # why\n",
        )
        .unwrap();
        let new = changes(&format!("{CHANGES}\nkeys|x.y|MOD + Y"));
        store.save(&new, &declared()).unwrap();
        assert_eq!(store.load().unwrap(), new);
        assert_eq!(parse(&fs::read_to_string(store.state()).unwrap()), new);
        let text = fs::read_to_string(store.toml()).unwrap();
        assert!(text.contains("# mine") && text.contains("# why"), "{text}");
        assert!(text.contains("[custom.2]\nkeys = \"MOD + M\""), "{text}");

        let new = changes("keys|x.y|MOD + Y\ncustom|custom.3|MOD + O|Other|x");
        store.save(&new, &declared()).unwrap();
        assert_eq!(store.load().unwrap(), new);
    }

    #[test]
    fn a_new_mistake_in_the_config_undoes_it() {
        let (_folder, store, fake) = store(Fake {
            errors: vec!["", "line 3: bad"],
            ..Fake::default()
        });
        store.write("off\tapps.files\n").unwrap();
        let problem = store.save(&changes(CHANGES), &declared()).unwrap_err();
        assert_eq!(problem.to_string(), "line 3: bad");
        assert_eq!(
            fs::read_to_string(store.state()).unwrap(),
            "off\tapps.files\n"
        );
        assert!(!store.toml().exists());
        assert_eq!(fake.lock().unwrap().reloads, 2);
    }

    #[test]
    fn what_is_not_applied_is_undone() {
        let (_folder, store, _) = store(Fake {
            is_stuck: true,
            ..Fake::default()
        });
        let problem = store.save(&changes("off|apps.files"), &declared());
        assert_eq!(problem.unwrap_err().to_string(), "Not applied: Files");
        assert!(!store.state().exists() && !store.toml().exists());
    }

    #[test]
    fn a_mistake_in_the_file_changes_nothing() {
        let (_folder, store, fake) = store(Fake::default());
        config::write_atomic(&store.toml(), "[keys]\nx = \"G\"\n").unwrap();
        assert!(store.save(&changes(CHANGES), &declared()).is_err());
        assert_eq!(fake.lock().unwrap().reloads, 0);
    }

    #[test]
    fn imports_once() {
        let (_folder, store, fake) = store(Fake::default());
        let old = store.paths.user_config.join("hypr/keybinds.conf");
        config::write_atomic(&old, "# only a comment\n").unwrap();
        assert!(!import(&store.paths).unwrap());
        config::write_atomic(&old, &render(&changes(CHANGES))).unwrap();
        assert!(import(&store.paths).unwrap());
        assert_eq!(store.load().unwrap(), changes(CHANGES));
        assert!(!import(&store.paths).unwrap());
        // Hyprland needs nothing after that.
        store.sync(&changes(CHANGES)).unwrap();
        assert_eq!(fake.lock().unwrap().reloads, 0);
    }
}
