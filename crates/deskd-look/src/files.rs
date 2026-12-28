//! Links, which is how most programs learn which theme or image to use.

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{fs, io};

use deskd_core::paths::Paths;

/// Make or change a link in one step, so that nobody finds it missing.
pub(crate) fn link(target: &Path, at: &Path) -> io::Result<()> {
    if let Some(folder) = at.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut part = at.to_owned().into_os_string();
    part.push(".tmp");
    let _ = fs::remove_file(&part); // left behind by a crash
    symlink(target, &part)?;
    fs::rename(&part, at)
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
