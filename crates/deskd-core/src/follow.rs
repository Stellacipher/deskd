//! Following a program that keeps printing lines.

use std::io::{self, BufRead, BufReader};
use std::process::{Child, ChildStdout, Command, Stdio};

/// A running program, as the lines it prints. It ends when the thread that started
/// it does, however that ends, so none is ever left behind.
pub struct Follow {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Follow {
    /// Start a program. Call this from the main thread.
    pub fn start(words: &[&str]) -> io::Result<Self> {
        // The kernel ends it, which also works when this program gets killed.
        let mut child = Command::new("setpriv")
            .args(["--pdeathsig", "TERM", "--"])
            .args(words)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let output = BufReader::new(child.stdout.take().expect("piped above"));
        Ok(Self { child, output })
    }
}

impl Iterator for Follow {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        let mut line = Vec::new();
        match self.output.read_until(b'\n', &mut line) {
            Ok(count) if count > 0 => {
                let line = String::from_utf8_lossy(&line);
                Some(line.strip_suffix('\n').unwrap_or(&line).to_owned())
            }
            _ => None,
        }
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
