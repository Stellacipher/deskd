//! Names processes by what they run: "menus.py (python3)", not just "python3".

use std::fs;
use std::path::Path;

use deskd_core::text::{clean, file_name};

use crate::stats::{Process, process_file};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Shell,
    Java,
    Python,
    Node,
    Perl,
    Ruby,
    Lua,
    Other,
}

impl Kind {
    fn of(name: &str) -> Option<Self> {
        if name == "java" {
            return Some(Self::Java);
        }
        if ["sh", "bash", "dash", "zsh", "fish", "ksh"].contains(&name) {
            return Some(Self::Shell);
        }
        let interpreter = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        Some(match interpreter {
            "python" | "pypy" => Self::Python,
            "node" => Self::Node,
            "perl" => Self::Perl,
            "ruby" => Self::Ruby,
            "lua" | "luajit" => Self::Lua,
            "gjs" | "php" => Self::Other,
            _ => return None,
        })
    }

    /// Options whose value is the next argument, which isn't the script.
    fn options_with_value(self) -> &'static [&'static str] {
        match self {
            Self::Shell => &["-o", "+o", "-O", "+O", "--rcfile", "--init-file"],
            Self::Java => &[
                "-cp",
                "-classpath",
                "--class-path",
                "-p",
                "--module-path",
                "--add-modules",
                "--add-opens",
                "--add-exports",
                "--add-reads",
            ],
            Self::Python => &["-W", "-X", "--check-hash-based-pycs"],
            Self::Node => &[
                "-r",
                "--require",
                "--import",
                "--loader",
                "-C",
                "--conditions",
            ],
            Self::Perl => &["-I"],
            Self::Ruby => &["-I", "-r"],
            Self::Lua => &["-l"],
            Self::Other => &[],
        }
    }

    /// Whether the option runs code in the command itself. That isn't shown, as it can
    /// be long and hold secrets.
    fn runs_code(self, option: &str) -> bool {
        match self {
            // These combine short options, as in "bash -lc".
            Self::Shell | Self::Python => {
                let letters = option.strip_prefix('-').and_then(|o| o.strip_suffix('c'));
                letters.is_some_and(|letters| letters.chars().all(|c| c.is_ascii_alphabetic()))
            }
            Self::Node => ["-e", "--eval", "-p", "--print"].contains(&option),
            Self::Perl => ["-e", "-E"].contains(&option),
            Self::Ruby | Self::Lua => option == "-e",
            Self::Java | Self::Other => false,
        }
    }

    /// The script, module or class among its arguments.
    fn script(self, arguments: &[&str]) -> Option<String> {
        let mut arguments = arguments.iter().copied();
        while let Some(argument) = arguments.next() {
            if self == Self::Python && argument == "-m" {
                return arguments.next().map(str::to_owned);
            }
            if self == Self::Java && ["-jar", "-m", "--module"].contains(&argument) {
                return arguments.next().map(|jar| file_name(jar).to_owned());
            }
            if self.runs_code(argument) {
                return Some("inline code".into());
            }
            if self.options_with_value().contains(&argument) {
                arguments.next();
            } else if argument == "--" {
                return arguments.next().map(|script| file_name(script).to_owned());
            } else if argument == "-" {
                return None; // the script comes from standard input
            } else if self == Self::Java && !argument.starts_with('-') {
                return argument.rsplit('.').next().map(str::to_owned);
            } else if !argument.starts_with(['-', '+']) {
                return Some(file_name(argument).to_owned());
            }
        }
        None
    }
}

/// The name to show for a process: its own if nothing better is known.
pub fn label(root: &Path, process: &Process) -> String {
    let name = &process.name;
    if is_version(name) {
        // Some apps run from a file named by version: .../claude/versions/2.1.0
        let program = root.join(format!("proc/{}/exe", process.pid));
        let folders = fs::read_link(program).ok();
        let mut folders = folders.iter().flat_map(|path| path.ancestors().skip(1));
        let app = folders
            .find_map(|folder| folder.file_name().filter(|name| *name != "versions"))
            .map(|app| clean(&format!("{} {name}", app.display())));
        return app.unwrap_or_else(|| clean(name));
    }
    let command = process_file(root, process.pid, "cmdline").unwrap_or_default();
    let arguments: Vec<&str> = command.trim_end_matches('\0').split('\0').collect();
    clean(&describe(name, &arguments))
}

fn is_version(name: &str) -> bool {
    let is_number = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    name.contains('.') && name.split('.').all(is_number)
}

fn describe(name: &str, arguments: &[&str]) -> String {
    let script = Kind::of(name).and_then(|kind| kind.script(arguments.get(1..)?));
    match script.filter(|script| !script.is_empty()) {
        Some(script) => format!("{script} ({name})"),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    use super::*;

    #[test]
    fn names_the_script() {
        for (command, expected) in [
            ("python3 /home/me/menus.py --prewarm", "menus.py (python3)"),
            ("python3 -I -X dev tool.py", "tool.py (python3)"),
            ("python3.15 -m http.server 80", "http.server (python3.15)"),
            ("python3 -c SECRET", "inline code (python3)"),
            ("python3 -Ic SECRET", "inline code (python3)"),
            ("python3 -", "python3"),
            ("python3", "python3"),
            ("bash /x/clock-field.sh", "clock-field.sh (bash)"),
            ("bash -o pipefail /x/run.sh a", "run.sh (bash)"),
            ("bash -lc SECRET", "inline code (bash)"),
            ("fish", "fish"),
            ("node --require ./hook.js /srv/app.js", "app.js (node)"),
            ("node --eval SECRET", "inline code (node)"),
            (
                "java -cp /a.jar:/b.jar -Xmx768m net.runelite.client.RuneLite",
                "RuneLite (java)",
            ),
            (
                "java -Xmx1g -jar /opt/server.jar nogui",
                "server.jar (java)",
            ),
            ("librewolf /home/me/page.html", "librewolf"),
            ("pythonista x.py", "pythonista"),
        ] {
            let arguments: Vec<&str> = command.split(' ').collect();
            assert_eq!(describe(arguments[0], &arguments), expected, "{command}");
        }
    }

    #[test]
    fn only_numbers_are_versions() {
        assert!(is_version("2.1.0"));
        for name in ["2", "2.", "v2.1", "python3.15"] {
            assert!(!is_version(name), "{name}");
        }
    }

    #[test]
    fn names_an_app_that_runs_from_a_version() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("proc/7")).unwrap();
        let link = root.path().join("proc/7/exe");
        std::os::unix::fs::symlink("/opt/claude/versions/2.1.0", link).unwrap();
        let mut process = Process {
            pid: 7,
            start: 1,
            name: "2.1.0".into(),
            ticks: 0,
            memory: 0,
        };
        assert_eq!(label(root.path(), &process), "claude 2.1.0");
        process.pid = 8;
        assert_eq!(label(root.path(), &process), "2.1.0");
    }

    #[test]
    fn a_running_script_can_have_spaces_in_its_name() {
        let folder = tempfile::tempdir().unwrap();
        let script = folder.path().join("my long\nscript.sh");
        fs::write(&script, "echo up; read x\n").unwrap();
        let mut child = Command::new("bash")
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let output = child.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut line).unwrap();
        let root = Path::new("/");
        let stat = process_file(root, child.id() as i32, "stat").unwrap();
        let process = Process::parse(&stat).unwrap().0;
        let running = label(root, &process);
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        child.wait().unwrap();
        assert_eq!(running, "my long script.sh (bash)");
        assert_eq!(label(root, &process), "bash");
    }
}
