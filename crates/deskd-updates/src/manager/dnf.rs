//! dnf5. Holds are versionlock entries.

use serde_json::Value;

use crate::packages::{Held, Pending, Waiting};
use crate::programs::{Programs, Updates};

pub fn held<P: Programs>(updates: &Updates<P>) -> Held {
    let text = updates.text(&["dnf5", "-q", "versionlock", "list"]);
    let text = text.unwrap_or_default();
    let names = text
        .lines()
        .filter_map(|line| line.strip_prefix("Package name: "));
    names.map(|name| (name.to_owned(), true)).collect()
}

/// None: the check failed.
fn check_upgrade<P: Programs>(updates: &Updates<P>, options: &[&str]) -> Option<Pending> {
    let words = [&["dnf5", "-q"], options, &["check-upgrade", "--json"]].concat();
    // 100 means that there are updates.
    let text = updates.programs.output(&words, &[0, 100])?;
    if text.trim().is_empty() {
        return Some(Pending::new());
    }
    let found: Value = serde_json::from_str(&text).ok()?;
    let upgrades = found["upgrades"].as_array().into_iter().flatten();
    // Holds apply to every architecture of a package, so show each name once.
    let upgrades = upgrades.filter_map(|package| {
        let (name, version) = (package["name"].as_str()?, package["evr"].as_str()?);
        let waiting = Waiting::new(format!("{name}  {version}"));
        Some((name.to_owned(), waiting))
    });
    Some(upgrades.collect())
}

pub fn pending<P: Programs>(updates: &Updates<P>) -> Option<Pending> {
    let mut pending = check_upgrade(updates, &[])?;
    let held = held(updates);
    if !held.is_empty() {
        // dnf leaves held packages out. disable_excludes brings them back, but also
        // ignores the packages that a repo is limited to, so take only held names.
        let all = check_upgrade(updates, &["--setopt=disable_excludes=*"])?;
        pending.extend(all.into_iter().filter(|(name, _)| held.contains_key(name)));
    }
    Some(pending)
}

fn history<P: Programs>(updates: &Updates<P>) -> Vec<Value> {
    let text = updates.text(&["dnf5", "history", "list", "--json"]);
    let entries = text.and_then(|text| serde_json::from_str(&text).ok());
    entries.unwrap_or_default()
}

pub fn last_update<P: Programs>(updates: &Updates<P>, since: i64) -> Option<(String, i64)> {
    history(updates).iter().find_map(|entry| {
        let start = entry["start_time"].as_i64()?;
        let is_it = start >= since && is_update(entry["command_line"].as_str()?);
        is_it.then(|| Some((entry["id"].as_u64()?.to_string(), start)))?
    })
}

pub fn changes<P: Programs>(updates: &Updates<P>, id: &str) -> Vec<String> {
    let text = updates.text(&["dnf5", "history", "info", id, "--json"]);
    let info: Option<Value> = text.and_then(|text| serde_json::from_str(&text).ok());
    let info = info.unwrap_or_default();
    let packages = info[0]["packages"].as_array().into_iter().flatten();
    let changes = packages.filter_map(|package| {
        let action = package["action"].as_str()?;
        // As in cups-libs-1:2.4-3.fc45.i686
        let mut parts = package["nevra"].as_str()?.rsplitn(3, '-');
        let (release, version, name) = (parts.next()?, parts.next()?, parts.next()?);
        let (release, arch) = release.rsplit_once('.')?;
        let version = version.strip_prefix("0:").unwrap_or(version);
        let note = match action {
            "Replaced" => return None,
            "Upgrade" => String::new(),
            other => format!("  ({})", other.to_lowercase()),
        };
        Some(format!("{name}.{arch}  {version}-{release}{note}"))
    });
    changes.collect()
}

/// Whether a command updated the system. system-upgrade doesn't count.
fn is_update(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.windows(2).any(|words| {
        let program = words[0].rsplit('/').next().unwrap_or_default();
        ["dnf", "dnf5"].contains(&program) && ["upgrade", "automatic"].contains(&words[1])
    })
}
