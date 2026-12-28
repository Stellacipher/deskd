//! Reading and changing TOML settings.

use std::io::Write;
use std::ops::Range;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{fmt, fs, io};

use serde::de::DeserializeOwned;
pub use toml_edit::{Array, Value};
use toml_edit::{DocumentMut, Item, Table, TableLike};

/// A settings file that can't be used, and where the mistake is.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigError {
    pub file: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}

impl ConfigError {
    fn new(path: &Path, message: impl fmt::Display) -> Self {
        // Parser messages can span lines, but these are shown on one.
        let message = message
            .to_string()
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(", ");
        Self {
            file: path.to_owned(),
            line: None,
            message,
        }
    }

    fn at(path: &Path, text: &str, span: Option<Range<usize>>, message: &str) -> Self {
        let before = span.and_then(|span| text.get(..span.start));
        let line = before.map(|before| before.matches('\n').count() + 1);
        Self {
            line,
            ..Self::new(path, message)
        }
    }
}

impl std::error::Error for ConfigError {}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            self.file
                .file_name()
                .unwrap_or(self.file.as_os_str())
                .display()
        )?;
        if let Some(line) = self.line {
            write!(f, ", line {line}")?;
        }
        write!(f, ": {}", self.message)
    }
}

pub enum Change {
    Set(Value),
    Remove,
}

fn read(path: &Path) -> Result<String, ConfigError> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result.map_err(|error| ConfigError::new(path, error)),
    }
}

/// Read a settings file. A missing one means defaults.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T, ConfigError> {
    let text = read(path)?;
    toml::from_str(&text)
        .map_err(|error| ConfigError::at(path, &text, error.span(), error.message()))
}

/// Change single keys, given as (table, key), and keep the rest of the file. An empty
/// table is the top of the file, and "a.b" is table b in a.
pub fn edit(path: &Path, changes: &[(&str, &str, Change)]) -> Result<(), ConfigError> {
    let changes = changes.iter().map(|(table, key, change)| {
        let names = table.split('.').filter(|name| !name.is_empty());
        (names.collect(), *key, change)
    });
    change(path, changes.collect())
}

/// Change keys of one table, which is reached through others with these names. The names
/// can have dots in them.
pub fn edit_table(
    path: &Path,
    names: &[&str],
    changes: Vec<(&str, Change)>,
) -> Result<(), ConfigError> {
    let changes = changes
        .iter()
        .map(|(key, change)| (names.to_vec(), *key, change));
    change(path, changes.collect())
}

/// Change keys of several tables in one step: (the names that lead to it, key, change).
pub fn edit_tables(path: &Path, changes: Vec<TableChange>) -> Result<(), ConfigError> {
    let changes = changes.iter().map(|(names, key, change)| {
        let names = names.iter().map(String::as_str);
        (names.collect(), key.as_str(), change)
    });
    change(path, changes.collect())
}

pub type TableChange = (Vec<String>, String, Change);

fn change(path: &Path, changes: Vec<(Vec<&str>, &str, &Change)>) -> Result<(), ConfigError> {
    let text = read(path)?;
    let mut document: DocumentMut = text.parse().map_err(|error: toml_edit::TomlError| {
        ConfigError::at(path, &text, error.span(), error.message())
    })?;
    for (names, key, change) in changes {
        let names = names.into_iter();
        let table = names.clone().collect::<Vec<_>>().join(".");
        let mut keys: &mut dyn TableLike = document.as_table_mut();
        if matches!(change, Change::Remove) && !has_table(keys, names.clone()) {
            continue;
        }
        for name in names {
            keys = keys
                .entry(name)
                .or_insert_with(|| {
                    let mut table = Table::new();
                    // No line for a table that only holds others.
                    table.set_implicit(true);
                    Item::Table(table)
                })
                .as_table_like_mut()
                .ok_or_else(|| ConfigError::new(path, format!("{table} should be a table")))?;
        }
        match change {
            Change::Remove if has_comment_above(keys, key) => empty(keys, key),
            Change::Remove => {
                keys.remove(key);
            }
            Change::Set(value) => {
                let mut value = value.clone();
                if let Some(old) = keys.get(key).and_then(Item::as_value) {
                    *value.decor_mut() = old.decor().clone(); // the comment behind it
                }
                match keys.get_mut(key) {
                    // Inserting it again would drop the comment above it.
                    Some(old) => *old = Item::Value(value),
                    None => {
                        keys.insert(key, Item::Value(value));
                    }
                }
            }
        }
    }
    let text = without_emptied(&document.to_string());
    write_atomic(path, &text).map_err(|error| ConfigError::new(path, error))
}

/// Stands for what gets removed, until only the comments above it are left.
const EMPTIED: &str = "deskd-removes-this";

fn has_comment_above(keys: &dyn TableLike, key: &str) -> bool {
    let decor = match keys.get(key) {
        Some(Item::Table(table)) => Some(table.decor()),
        // What is on a line of its own, unlike the keys of an inline table.
        Some(Item::Value(_)) => keys.key(key).map(|key| key.leaf_decor()),
        _ => None,
    };
    let above = decor.and_then(|decor| decor.prefix()?.as_str());
    above.is_some_and(|above| above.contains('#'))
}

/// Mark a key or a table for `without_emptied`. The comment above it can be about more,
/// such as the whole file.
fn empty(keys: &mut dyn TableLike, key: &str) {
    match keys.get_mut(key) {
        Some(Item::Table(table)) => {
            table.clear();
            table.set_implicit(false);
            table.insert(EMPTIED, Item::Value(true.into()));
        }
        Some(item) => *item = Item::Value(EMPTIED.into()),
        None => {}
    }
}

fn without_emptied(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.split_inclusive('\n') {
        if !line.contains(EMPTIED) {
            lines.push(line);
        } else if line.starts_with(EMPTIED) {
            lines.pop(); // the table's own line
        }
    }
    lines.concat()
}

fn has_table<'a>(table: &dyn TableLike, mut names: impl Iterator<Item = &'a str>) -> bool {
    let Some(name) = names.next() else {
        return true;
    };
    let inner = table.get(name).and_then(Item::as_table_like);
    inner.is_some_and(|inner| has_table(inner, names))
}

/// Replace a file in one step, so that nobody reads half of it. It keeps its permissions.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let path = behind_links(path)?;
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = part_of(&path);
    let written = write_like(&path, &part, text).and_then(|()| fs::rename(&part, &path));
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written
}

/// Where to prepare what replaces a file. The name is new each time, as several of deskd's
/// programs can write the same file at once.
pub fn part_of(path: &Path) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut part = path.to_owned().into_os_string();
    part.push(format!(".{}-{count}.tmp", std::process::id()));
    part.into()
}

/// Write a new file with the permissions of another, if that exists.
fn write_like(old: &Path, new: &Path, text: &str) -> io::Result<()> {
    let permissions = match fs::metadata(old) {
        Ok(old) => Some(old.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    if let Some(permissions) = &permissions {
        options.mode(permissions.mode() & 0o777); // never readable by more, even briefly
    }
    let mut file = options.open(new)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.write_all(text.as_bytes())
}

/// The file that links lead to, even if it doesn't exist yet. Settings are often links
/// into a dotfiles repo, and should stay links.
fn behind_links(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_owned();
    for _ in 0..40 {
        let Ok(target) = fs::read_link(&path) else {
            return Ok(path);
        };
        path = path.parent().unwrap_or(Path::new("")).join(target);
    }
    Err(io::Error::other("its links lead in a circle"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    #[serde(default, deny_unknown_fields)]
    struct Sample {
        a: i64,
        b: i64,
    }

    fn sample(text: &str) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sample.toml");
        fs::write(&path, text).unwrap();
        (folder, path)
    }

    #[test]
    fn missing_file_is_defaults() {
        assert_eq!(
            load::<Sample>(Path::new("/nonexistent/x.toml")),
            Ok(Sample::default())
        );
    }

    #[test]
    fn reads_values() {
        let (_folder, path) = sample("b = 2\n");
        assert_eq!(load::<Sample>(&path), Ok(Sample { a: 0, b: 2 }));
    }

    #[test]
    fn mistake_names_file_and_line() {
        let (_folder, path) = sample("a = 1\nb = \"x\"\n");
        let error = load::<Sample>(&path).unwrap_err();
        assert_eq!(error.line, Some(2));
        assert!(
            error.to_string().starts_with("sample.toml, line 2: "),
            "{error}"
        );
        assert!(!error.to_string().contains('\n'), "{error}");
    }

    #[test]
    fn unknown_key_is_a_mistake() {
        let (_folder, path) = sample("c = 1\n");
        assert_eq!(load::<Sample>(&path).unwrap_err().line, Some(1));
    }

    #[test]
    fn edit_keeps_comments_and_order() {
        let (_folder, path) = sample("# top\n[t]\nb = 1 # why\na = 2\n");
        edit(&path, &[("t", "b", Change::Set(3.into()))]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# top\n[t]\nb = 3 # why\na = 2\n"
        );
    }

    #[test]
    fn edit_keeps_comments_above_what_changes() {
        let (_folder, path) =
            sample("# mine\n\n# why a\na = 1 # behind\n\n# t\n[t]\n# why b\nb = 2\n");
        let set = |table, key| (table, key, Change::Set(9.into()));
        edit(&path, &[set("", "a"), set("t", "b")]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# mine\n\n# why a\na = 9 # behind\n\n# t\n[t]\n# why b\nb = 9\n"
        );
    }

    #[test]
    fn remove_keeps_comments_above() {
        let remove = |table, key| (table, key, Change::Remove);
        let after = |text: &str, change| {
            let (_folder, path) = sample(text);
            edit(&path, &[change]).unwrap();
            fs::read_to_string(&path).unwrap()
        };
        assert_eq!(
            after("# top\na = [\n  1,\n]\nb = 2\n", remove("", "a")),
            "# top\nb = 2\n"
        );
        assert_eq!(
            after("[t]\n# last\na = 1 # x\n", remove("t", "a")),
            "[t]\n# last\n"
        );
        // A whole table, with those in it.
        assert_eq!(
            after(
                "# top\n[t]\na = 1\n[t.u]\nb = 1\n\n[v]\nc = 1\n",
                remove("", "t")
            ),
            "# top\n\n[v]\nc = 1\n"
        );
        assert_eq!(
            after("# top\nt = { a = 1, b = 2 }\n", remove("t", "a")),
            "# top\nt = { b = 2 }\n"
        );
    }

    #[test]
    fn edit_creates_file_folder_and_table() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/sample.toml");
        edit(&path, &[("t", "a", Change::Set(true.into()))]).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "[t]\na = true\n");
    }

    #[test]
    fn remove_leaves_other_keys() {
        let (_folder, path) = sample("[t]\na = 1\nb = 2\n");
        edit(
            &path,
            &[("t", "a", Change::Remove), ("u", "x", Change::Remove)],
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "[t]\nb = 2\n");
    }

    #[test]
    fn edit_reaches_the_top_and_tables_in_tables() {
        let (_folder, path) = sample("# top\n[t]\na = 1\n");
        let remove = |table, key| (table, key, Change::Remove);
        edit(
            &path,
            &[
                ("", "name", Change::Set("x".into())),
                ("u.v", "a", Change::Set(1.into())),
                remove("u.w", "a"),
                remove("t.a", "a"),
            ],
        )
        .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, "name = \"x\"\n# top\n[t]\na = 1\n\n[u.v]\na = 1\n");
        edit(&path, &[remove("u.v", "a"), remove("", "name")]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# top\n[t]\na = 1\n\n[u.v]\n"
        );
    }

    #[test]
    fn edit_refuses_a_broken_file() {
        let (_folder, path) = sample("[t]\na = \n");
        let error = edit(&path, &[("t", "a", Change::Set(1.into()))]).unwrap_err();
        assert_eq!(error.line, Some(2));
        assert_eq!(fs::read_to_string(&path).unwrap(), "[t]\na = \n");
    }

    #[test]
    fn edit_refuses_a_value_where_the_table_goes() {
        let (_folder, path) = sample("t = 1\n");
        assert!(edit(&path, &[("t", "a", Change::Set(1.into()))]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "t = 1\n");
    }

    #[test]
    fn write_keeps_permissions() {
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o600, 0o664] {
            let (_folder, path) = sample("old");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            write_atomic(&path, "new").unwrap();
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                mode
            );
        }
    }

    #[test]
    fn write_goes_through_links_to_nothing() {
        use std::os::unix::fs::symlink;
        let folder = tempfile::tempdir().unwrap();
        let link = folder.path().join("link.toml");
        symlink("next.toml", &link).unwrap();
        symlink("new/sample.toml", folder.path().join("next.toml")).unwrap();
        write_atomic(&link, "new").unwrap();
        assert!(link.is_symlink() && folder.path().join("next.toml").is_symlink());
        let written = fs::read_to_string(folder.path().join("new/sample.toml"));
        assert_eq!(written.unwrap(), "new");

        let circle = folder.path().join("circle");
        symlink("circle", &circle).unwrap();
        assert!(write_atomic(&circle, "new").is_err());
        assert!(circle.is_symlink());
    }

    #[test]
    fn writers_do_not_disturb_each_other() {
        let (folder, path) = sample("old");
        let write = |text: &'static str| {
            let path = path.clone();
            move || (0..200).try_for_each(|_| write_atomic(&path, text))
        };
        let other = std::thread::spawn(write("aaaa"));
        write("bb")().unwrap();
        other.join().unwrap().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text == "aaaa" || text == "bb", "{text}");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn write_goes_through_a_symlink() {
        let (folder, path) = sample("old");
        let link = folder.path().join("link.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        write_atomic(&link, "new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(
            fs::read_dir(folder.path()).unwrap().count(),
            2,
            "a temporary file was left"
        );
    }
}
