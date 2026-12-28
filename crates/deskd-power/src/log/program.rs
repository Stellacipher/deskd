//! Which program a process belongs to.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use deskd_core::text::file_name;

/// A process whose parent is one of these is the top of its program's tree.
const SESSION: [&str; 5] = [
    "systemd",
    "Hyprland",
    "start-hyprland",
    "sddm-helper",
    "sddm",
];
const SHELLS: [&str; 5] = ["sh", "bash", "dash", "zsh", "fish"];
const INTERPRETERS: [&str; 4] = ["python", "perl", "node", "ruby"];
/// Java options whose value is the next argument rather than after "=".
const JAVA_OPTIONS_WITH_VALUE: [&str; 13] = [
    "-cp",
    "-classpath",
    "--class-path",
    "-p",
    "--module-path",
    "--upgrade-module-path",
    "--add-modules",
    "--add-opens",
    "--add-exports",
    "--add-reads",
    "--patch-module",
    "--limit-modules",
    "--enable-native-access",
];
const KERNEL_THREADS: i32 = 2;

pub struct Process {
    /// Up to 15 bytes of its name.
    pub name: String,
    pub parent: i32,
    /// The processor time it used so far.
    pub ticks: u64,
}

pub struct Names<'a> {
    proc: PathBuf,
    processes: &'a HashMap<i32, Process>,
    arguments: RefCell<HashMap<i32, Rc<Vec<String>>>>,
}

impl<'a> Names<'a> {
    pub fn new(root: &Path, processes: &'a HashMap<i32, Process>) -> Self {
        Self {
            proc: root.join("proc"),
            processes,
            arguments: RefCell::default(),
        }
    }

    /// The name of the highest process below the session or an interactive shell that
    /// isn't only there to start another. `pid` must be one of the processes.
    pub fn program(&self, pid: i32) -> String {
        let mut process = &self.processes[&pid];
        if pid == KERNEL_THREADS || process.parent == KERNEL_THREADS {
            return "kernel".into();
        }
        // A Java program inside a launcher's Flatpak, such as RuneLite in Bolt, is its own.
        if let Some(name) = java_program(&self.arguments(pid)) {
            return name;
        }
        if let Some(name) = self.app(pid) {
            return name;
        }
        let mut chain = vec![pid];
        while process.parent > 1
            && !SESSION.contains(&process.name.as_str())
            && !chain.contains(&process.parent)
            && let Some(parent) = self.processes.get(&process.parent)
            && !SESSION.contains(&parent.name.as_str())
            && !self.is_interactive_shell(process.parent, parent)
        {
            chain.push(process.parent);
            process = parent;
        }
        let top = chain.iter().rev().find(|pid| !self.only_starts(**pid));
        self.own_name(*top.unwrap_or(&pid))
    }

    fn arguments(&self, pid: i32) -> Rc<Vec<String>> {
        let mut known = self.arguments.borrow_mut();
        let arguments = known.entry(pid).or_insert_with(|| {
            let text = fs::read(self.proc.join(pid.to_string()).join("cmdline"));
            let text = text.unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            let found: Vec<&str> = text.split('\0').filter(|text| !text.is_empty()).collect();
            // Chromium's and Firefox's children turn theirs into one text.
            let found = match found[..] {
                [only] => only.split(' ').collect(),
                _ => found,
            };
            Rc::new(found.into_iter().map(str::to_owned).collect())
        });
        Rc::clone(arguments)
    }

    /// The name of the desktop app that systemd or Flatpak started it for.
    fn app(&self, pid: i32) -> Option<String> {
        let groups = fs::read_to_string(self.proc.join(pid.to_string()).join("cgroup")).ok()?;
        app_of_unit(file_name(groups.trim()))
    }

    fn is_interactive_shell(&self, pid: i32, process: &Process) -> bool {
        let arguments = self.arguments(pid);
        SHELLS.contains(&process.name.as_str())
            && arguments.iter().skip(1).all(|text| text.starts_with('-'))
    }

    /// Whether it is a `sh -c`.
    fn only_starts(&self, pid: i32) -> bool {
        SHELLS.contains(&self.processes[&pid].name.as_str())
            && self.arguments(pid).iter().skip(1).any(|text| text == "-c")
    }

    /// Its program's file name, or the script's if that is an interpreter.
    fn own_name(&self, pid: i32) -> String {
        let arguments = self.arguments(pid);
        let kernel_name = &self.processes[&pid].name;
        let Some(first) = arguments.first() else {
            return kernel_name.clone();
        };
        if let Some(name) = java_program(&arguments) {
            return name;
        }
        let name = file_name(first).trim_start_matches('-');
        if is_interpreter(name)
            && !arguments.iter().any(|text| text == "-c")
            && let Some(script) = arguments[1..].iter().find(|text| !text.starts_with('-'))
        {
            return file_name(script).to_owned();
        }
        let name = if name.is_empty() { kernel_name } else { name };
        name.to_owned()
    }
}

/// Whether it is an interpreter, with or without a version.
fn is_interpreter(name: &str) -> bool {
    let all = SHELLS.iter().chain(&INTERPRETERS);
    all.filter_map(|known| name.strip_prefix(known))
        .any(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// The main class or jar of a Java command line.
fn java_program(arguments: &[String]) -> Option<String> {
    if file_name(arguments.first()?) != "java" {
        return None;
    }
    let last_part = |text: &str| {
        let name = text.rsplit('.').next().unwrap_or(text);
        (!name.is_empty()).then(|| name.to_owned())
    };
    let mut arguments = arguments[1..].iter().map(String::as_str);
    while let Some(argument) = arguments.next() {
        if ["-jar", "-m", "--module"].contains(&argument) {
            return last_part(file_name(arguments.next()?).trim_end_matches(".jar"));
        }
        if JAVA_OPTIONS_WITH_VALUE.contains(&argument) {
            arguments.next();
        } else if !argument.starts_with('-') {
            return last_part(argument);
        }
    }
    None
}

/// The app in a unit's name, such as Bolt in `app-flatpak-com.adamcake.Bolt-123.scope`.
fn app_of_unit(unit: &str) -> Option<String> {
    let unit = unit
        .strip_suffix(".scope")
        .or_else(|| unit.strip_suffix(".service"))?
        .strip_prefix("app-")?;
    let unit = unit.strip_prefix("flatpak-").unwrap_or(unit);
    let unit = unit.split_once('@').map_or(unit, |(name, _)| name);
    let name = match unit.rsplit_once('-') {
        Some((name, id)) if !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit()) => name,
        _ => unit,
    };
    let name = name.trim_end_matches(".desktop").rsplit('.').next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests;
