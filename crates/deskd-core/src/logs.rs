//! Cleans up the logs of updates and scans.

use std::path::Path;
use std::time::{Duration, SystemTime};
use std::{fs, io};

use crate::paths::Paths;

const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The folders in the cache, and how the names of the logs in them start.
const LOGS: [(&str, &[&str]); 2] = [("updates", &["update-", "auto-"]), ("clamav", &["scan-"])];

/// Delete the logs that didn't change for 30 days.
pub fn remove_old(paths: &Paths) {
    for (folder, names) in LOGS {
        let folder = paths.cache.join(folder);
        if let Err(error) = remove_before(&folder, names, SystemTime::now() - KEPT)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("old logs in {}: {error}", folder.display());
        }
    }
}

fn remove_before(folder: &Path, names: &[&str], time: SystemTime) -> io::Result<()> {
    for file in fs::read_dir(folder)? {
        let file = file?;
        let name = file.file_name();
        let name = name.to_string_lossy();
        let is_log = names.iter().any(|start| name.starts_with(start)) && name.ends_with(".log");
        if is_log && file.metadata()?.modified()? < time {
            fs::remove_file(file.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_logs_go() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: home.path().join("config"),
            state: home.path().join("state"),
            cache: home.path().join("cache"),
            user_config: home.path().join("user"),
            root: home.path().join("root"),
            home: home.path().to_owned(),
        };
        remove_old(&paths); // there are none yet
        let add = |name: &str, days: u64| {
            let path = paths.cache.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
            fs::File::create(path).unwrap().set_modified(time).unwrap();
        };
        let kept = [
            ("clamav/scan-20261220-120000.log", 29),
            ("clamav/notes.log", 99),
            ("clamav/scan-list.txt", 99),
            ("updates/update-20261220-120000.log", 0),
            ("other/scan-20260101-120000.log", 99),
        ];
        let old = [
            ("clamav/scan-20261101-120000.log", 31),
            ("updates/update-20261101-120000.log", 31),
            ("updates/auto-dnf-1700000000.log", 400),
        ];
        kept.iter()
            .chain(&old)
            .for_each(|(name, days)| add(name, *days));
        remove_old(&paths);
        let is_there = |(name, _): &(&str, u64)| paths.cache.join(name).exists();
        assert!(kept.iter().all(is_there));
        assert_eq!(old.iter().filter(|log| is_there(log)).count(), 0);
    }
}
