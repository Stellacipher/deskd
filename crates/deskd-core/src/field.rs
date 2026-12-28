//! What the bar fields share. Waybar runs each one and shows every line it prints.

use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, process, thread};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use serde::Serialize;

use crate::paths::Paths;

/// A field's text and CSS classes.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Field {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    pub class: Vec<&'static str>,
}

/// Prints a field whenever it changed.
#[derive(Default)]
pub struct Printer {
    last: String,
}

impl Printer {
    pub fn print(&mut self, field: &impl Serialize) -> io::Result<()> {
        let line = serde_json::to_string(field)?;
        if line != self.last {
            let mut output = io::stdout().lock();
            writeln!(output, "{line}")?;
            output.flush()?;
            self.last = line;
        }
        Ok(())
    }
}

/// End this program as soon as nobody reads its output any more, so that no field
/// stays behind when Waybar goes away.
pub fn end_with_reader() {
    thread::spawn(|| {
        let output = io::stdout();
        loop {
            // Asks for nothing: a reader that left is always reported.
            let mut wait = [PollFd::new(&output, PollFlags::empty())];
            match poll(&mut wait, None) {
                Err(Errno::INTR) => {}
                _ => process::exit(0),
            }
        }
    });
}

/// The file that exists while a menu is open, for the field that opens it.
pub struct Marker {
    file: PathBuf,
    changes: Option<OwnedFd>,
}

impl Marker {
    pub fn new(paths: &Paths, menu: &str) -> Self {
        let _ = fs::create_dir_all(&paths.state); // to watch it
        let changes = watch(&paths.state);
        Self {
            file: Self::file(paths, menu),
            changes: changes.ok(),
        }
    }

    fn file(paths: &Paths, menu: &str) -> PathBuf {
        paths.state.join(format!("{menu}-open"))
    }

    /// Tell the field whether its menu is open.
    pub fn set(paths: &Paths, menu: &str, open: bool) {
        let file = Self::file(paths, menu);
        // Without it the field only looks as if the menu were closed.
        let _ = if open {
            fs::create_dir_all(&paths.state).and_then(|()| fs::write(file, ""))
        } else {
            fs::remove_file(file)
        };
    }

    pub fn is_there(&self) -> bool {
        self.file.exists()
    }

    /// Wait until the menu opens or closes, or until a time. The time is one on the
    /// wall clock, so this also ends right after a sleep that lasted past it, and
    /// when the clock is set.
    pub fn wait(&self, until: SystemTime) -> io::Result<()> {
        let timer = timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC)?;
        let until = until.duration_since(UNIX_EPOCH).unwrap_or_default();
        let until = Timespec {
            tv_sec: until.as_secs().try_into().unwrap_or(i64::MAX),
            tv_nsec: until.subsec_nanos().into(),
        };
        let never = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        timerfd_settime(
            &timer,
            TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
            &Itimerspec {
                it_interval: never,
                it_value: until,
            },
        )?;
        let mut wait = vec![PollFd::new(&timer, PollFlags::IN)];
        wait.extend(
            self.changes
                .iter()
                .map(|changes| PollFd::new(changes, PollFlags::IN)),
        );
        match poll(&mut wait, None) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
        if let Some(changes) = &self.changes {
            // What changed doesn't matter. Reading only makes room for the next.
            let mut buffer = [0; 4096];
            while rustix::io::read(changes, &mut buffer).is_ok_and(|count| count > 0) {}
        }
        Ok(())
    }
}

fn watch(folder: &Path) -> io::Result<OwnedFd> {
    let changes = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    let kinds = WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE;
    inotify::add_watch(&changes, folder, kinds)?;
    Ok(changes)
}

/// Wait until something writes to a file.
pub fn wait_for_write(changes: &OwnedFd) -> io::Result<()> {
    let mut buffer = [0; 4096];
    rustix::io::retry_on_intr(|| rustix::io::read(changes, &mut buffer))?;
    Ok(())
}

/// Watch a file for `wait_for_write`.
pub fn watch_writes(file: &Path) -> io::Result<OwnedFd> {
    let changes = inotify::init(CreateFlags::CLOEXEC)?;
    inotify::add_watch(&changes, file, WatchFlags::CLOSE_WRITE)?;
    Ok(changes)
}
