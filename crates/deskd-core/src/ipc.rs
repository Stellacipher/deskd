//! How the `deskd` command asks the running daemon for something.
//!
//! The command sends one line, such as "toggle pointer". The daemon answers with
//! nothing if it worked, or with what went wrong.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, thread};

const TIMEOUT: Duration = Duration::from_secs(2);
/// Far longer than any request.
const LONGEST: u64 = 4096;

/// Where the daemon listens. None: there is no session.
pub fn socket() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("deskd.sock"))
}

/// Send a request and return the answer.
pub fn ask(socket: &Path, request: &str) -> io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    writeln!(stream, "{request}")?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

/// Answer requests, each on its own thread, so that a silent one holds up nobody.
pub fn listen(
    socket: &Path,
    answer: impl Fn(String) -> String + Clone + Send + 'static,
) -> io::Result<()> {
    // Left behind by the last daemon. Only one runs at a time.
    match fs::remove_file(socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(socket)?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = answer.clone();
            thread::spawn(move || respond(stream, answer));
        }
    });
    Ok(())
}

fn respond(mut stream: UnixStream, answer: impl Fn(String) -> String) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut request = String::new();
    BufReader::new(&stream)
        .take(LONGEST)
        .read_line(&mut request)?;
    if request.ends_with('\n') {
        stream.write_all(answer(request.trim_end().to_owned()).as_bytes())?;
    }
    Ok(())
}
