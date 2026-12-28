//! Links, which is how most programs learn which theme or image to use.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{fs, io};

use deskd_core::config::part_of;
use deskd_core::paths::Paths;

/// Make or change a link in one step, so that nobody finds it missing.
pub(crate) fn link(target: &Path, at: &Path) -> io::Result<()> {
    if let Some(folder) = at.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = part_of(at);
    symlink(target, &part)?;
    let changed = fs::rename(&part, at);
    if changed.is_err() {
        let _ = fs::remove_file(&part);
    }
    changed
}

/// `~/x` in a setting means a file in the home folder.
pub fn expand(paths: &Paths, path: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => paths.home.join(rest),
        Err(_) => path.to_owned(),
    }
}

/// The other way around, so that settings also fit another home folder.
pub(crate) fn shorten(paths: &Paths, path: &Path) -> PathBuf {
    match path.strip_prefix(&paths.home) {
        Ok(rest) => Path::new("~").join(rest),
        Err(_) => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_can_be_changed_from_two_places() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path().join("link");
        let change = |target: &'static str| {
            let at = at.clone();
            move || (0..500).try_for_each(|_| link(Path::new(target), &at))
        };
        let other = std::thread::spawn(change("a"));
        change("b")().unwrap();
        other.join().unwrap().unwrap();
        assert!(at.is_symlink());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
