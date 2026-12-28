//! Shows the bar over a fullscreen window while the pointer is at the top edge.
//!
//! Waybar covers fullscreen windows, so it has to be hidden while there is one. The
//! pointer is only looked at during that time.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fs, thread};

use deskd_core::hypr::{Bar, Hypr};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, Signal, kill_process};

/// Hyprland's events after which there may be a fullscreen window, or none any more.
/// deskd sends "custom" when the reveal is turned on or off.
const EVENTS: [&[u8]; 8] = [
    b"fullscreen",
    b"workspace",
    b"workspacev2",
    b"focusedmon",
    b"activewindowv2",
    b"closewindow",
    b"movewindowv2",
    b"custom",
];
/// How often to look at the pointer.
const LOOK: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 100_000_000,
};

/// How close to the top edge the pointer must get.
const EDGE: i32 = 2;
/// How long Waybar may take to follow a signal. Another one would undo the first.
const PATIENCE: Duration = Duration::from_millis(500);

/// What decides whether the bar should show.
#[derive(Clone, Copy)]
struct Situation {
    fullscreen: bool,
    /// Whether the pointer may bring the bar back.
    reveal: bool,
    visible: bool,
    pointer: i32,
    /// The bar's lower end.
    bottom: i32,
}

fn should_show(now: Situation) -> bool {
    if !now.fullscreen {
        return true;
    }
    now.reveal
        && if now.visible {
            now.pointer <= now.bottom
        } else {
            now.pointer < EDGE
        }
}

/// Remembers when Waybar was last told to change.
#[derive(Default)]
struct Signals {
    last: Option<Instant>,
}

impl Signals {
    /// Whether to tell Waybar now.
    fn needed(&mut self, visible: bool, wanted: bool, now: Instant) -> bool {
        if visible == wanted {
            self.last = None;
            return false;
        }
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < PATIENCE)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// Turn the reveal on or off. Without it, the bar stays hidden until the window leaves
/// fullscreen.
pub fn set_reveal(hypr: Option<&Hypr>, on: bool) {
    // An event of its own makes `run` look again.
    if REVEAL.swap(on, Ordering::Relaxed) != on
        && let Some(hypr) = hypr
        && let Err(error) = hypr.request(r#"/dispatch hl.dsp.event("bar-over-fullscreen")"#)
    {
        eprintln!("bar over fullscreen: {error}");
    }
}

static REVEAL: AtomicBool = AtomicBool::new(true);

/// Keep the bar right until Hyprland ends.
pub fn run(hypr: &Hypr) {
    // Hyprland can be too busy to answer once.
    while let Err(error) = follow(hypr) {
        eprintln!("bar over fullscreen: {error}");
        thread::sleep(Duration::from_secs(1));
    }
}

fn follow(hypr: &Hypr) -> io::Result<()> {
    let mut events = hypr.events()?;
    let mut unfinished = Vec::new();
    let mut signals = Signals::default();
    let mut fullscreen = is_fullscreen(hypr)?;
    loop {
        let reveal = REVEAL.load(Ordering::Relaxed);
        let mut look = false;
        if let Some((bar, pointer)) = look_at_bar(hypr)? {
            let wanted = should_show(Situation {
                fullscreen,
                reveal,
                visible: bar.visible,
                pointer,
                bottom: bar.bottom,
            });
            if signals.needed(bar.visible, wanted, Instant::now()) {
                toggle(bar.pid);
            }
            look = wanted != bar.visible || (fullscreen && reveal);
        }
        let mut wait = [PollFd::new(&events, PollFlags::IN)];
        let ready = rustix::io::retry_on_intr(|| poll(&mut wait, look.then_some(&LOOK)))?;
        if ready > 0 {
            match read_events(&mut events, &mut unfinished)? {
                None => return Ok(()),
                Some(true) => fullscreen = is_fullscreen(hypr)?,
                Some(false) => {}
            }
        }
    }
}

fn is_fullscreen(hypr: &Hypr) -> io::Result<bool> {
    Ok(hypr.query("activeworkspace")?["hasfullscreen"] == true)
}

/// The bar on the screen that has the pointer, or else on any, and the pointer's place.
/// Both are measured from the top of that screen.
fn look_at_bar(hypr: &Hypr) -> io::Result<Option<(Bar, i32)>> {
    let (layers, mut screens) = (hypr.query("layers")?, hypr.screens()?);
    let position = hypr.query("cursorpos")?;
    let at = |key: &str| i32::try_from(position[key].as_i64()?).ok();
    let (Some(x), Some(y)) = (at("x"), at("y")) else {
        return Err(io::Error::other("no pointer position"));
    };
    screens.sort_by_key(|screen| !screen.contains(x, y));
    Ok(screens.iter().find_map(|screen| {
        let mut bar = Bar::on(&layers, &screen.name)?;
        bar.bottom -= screen.y;
        let pointer = if screen.contains(x, y) {
            y - screen.y
        } else {
            i32::MAX
        };
        Some((bar, pointer))
    }))
}

/// Returns whether an event of interest came, or None once Hyprland is gone.
fn read_events(events: &mut UnixStream, unfinished: &mut Vec<u8>) -> io::Result<Option<bool>> {
    let mut buffer = [0; 4096];
    let count = match events.read(&mut buffer) {
        Ok(0) => return Ok(None),
        Ok(count) => count,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
        Err(error) => return Err(error),
    };
    unfinished.extend_from_slice(&buffer[..count]);
    let end = unfinished
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |end| end + 1);
    let lines: Vec<u8> = unfinished.drain(..end).collect();
    Ok(Some(lines.split(|byte| *byte == b'\n').any(|line| {
        let name = line.split(|byte| *byte == b'>').next();
        name.is_some_and(|name| EVENTS.contains(&name))
    })))
}

/// Tell Waybar to show or hide.
fn toggle(pid: i32) {
    // The signal would end Waybar until it is prepared for it, shortly after starting.
    if handles_signal(pid)
        && let Some(pid) = Pid::from_raw(pid)
    {
        let _ = kill_process(pid, Signal::USR1); // it can have ended just now
    }
}

fn handles_signal(pid: i32) -> bool {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let caught = status.lines().find_map(|line| line.strip_prefix("SigCgt:"));
    let caught = caught.and_then(|signals| u64::from_str_radix(signals.trim(), 16).ok());
    caught.is_some_and(|signals| signals & (1 << (Signal::USR1.as_raw() - 1)) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIDDEN: Situation = Situation {
        fullscreen: true,
        reveal: true,
        visible: false,
        pointer: 400,
        bottom: 29,
    };
    const SHOWN: Situation = Situation {
        visible: true,
        ..HIDDEN
    };

    #[test]
    fn shows_without_a_fullscreen_window() {
        assert!(should_show(Situation {
            fullscreen: false,
            ..HIDDEN
        }));
        assert!(should_show(Situation {
            fullscreen: false,
            reveal: false,
            ..HIDDEN
        }));
    }

    #[test]
    fn shows_only_at_the_top_edge() {
        assert!(!should_show(HIDDEN));
        assert!(!should_show(Situation {
            pointer: 2,
            ..HIDDEN
        }));
        assert!(should_show(Situation {
            pointer: 1,
            ..HIDDEN
        }));
    }

    #[test]
    fn stays_while_the_pointer_is_on_it() {
        assert!(should_show(Situation {
            pointer: 29,
            ..SHOWN
        }));
        assert!(!should_show(Situation {
            pointer: 30,
            ..SHOWN
        }));
    }

    #[test]
    fn stays_hidden_when_turned_off() {
        for bar in [HIDDEN, SHOWN] {
            assert!(!should_show(Situation {
                reveal: false,
                pointer: 0,
                ..bar
            }));
        }
    }

    #[test]
    fn a_signal_gets_time_to_work() {
        let (mut signals, now) = (Signals::default(), Instant::now());
        assert!(!signals.needed(true, true, now));
        assert!(signals.needed(true, false, now));
        assert!(!signals.needed(true, false, now + Duration::from_millis(100)));
        assert!(
            signals.needed(true, false, now + Duration::from_millis(600)),
            "it was lost"
        );
        // It worked, so the next change needn't wait.
        assert!(!signals.needed(false, false, now + Duration::from_millis(650)));
        assert!(signals.needed(false, true, now + Duration::from_millis(700)));
    }

    /// A bar's process that counts its signals, on a screen below another.
    #[test]
    fn reveals_at_the_edge_of_a_lower_screen() {
        use std::io::Write;
        use std::os::unix::net::UnixListener;
        use std::process::{Command, Stdio};
        use std::sync::atomic::AtomicI64;
        static POINTER: AtomicI64 = AtomicI64::new(1300);

        let folder = tempfile::tempdir().unwrap();
        let count = folder.path().join("count");
        let script =
            "trap 'printf x >>\"$0\"' USR1; echo ready; while read -t 9 a || :; do :; done";
        let mut bar = Command::new("bash")
            .args(["-c", script])
            .arg(&count)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0; 6];
        bar.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
        let events = UnixListener::bind(folder.path().join(".socket2.sock")).unwrap();
        let listener = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
        let pid = bar.id();
        thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buffer = [0; 99];
                let length = stream.read(&mut buffer).unwrap();
                let layer = |y: i64| {
                    serde_json::json!({"levels": {"1": [
                        {"namespace": "waybar", "pid": pid, "y": y, "h": 27}]}})
                };
                let screen = |name: &str, y: i64| {
                    serde_json::json!({"name": name, "focused": y > 0, "x": 0, "y": y,
                        "width": 1280, "height": 800, "scale": 1.0, "transform": 0})
                };
                let reply = match &buffer[..length] {
                    b"j/layers" => serde_json::json!({"A": layer(2), "B": layer(802)}),
                    b"j/activeworkspace" => serde_json::json!({"hasfullscreen": true}),
                    b"j/cursorpos" => {
                        serde_json::json!({"x": 5, "y": POINTER.load(Ordering::Relaxed)})
                    }
                    _ => serde_json::json!([screen("A", 0), screen("B", 800)]),
                };
                stream.write_all(reply.to_string().as_bytes()).unwrap();
            }
        });
        let hypr = Hypr::at(folder.path().to_owned());
        let follower = thread::spawn(move || follow(&hypr));
        let (connection, _) = events.accept().unwrap();
        thread::sleep(Duration::from_millis(300));
        let early = count.exists();
        POINTER.store(801, Ordering::Relaxed);
        let start = Instant::now();
        while !count.exists() && start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(20));
        }
        let revealed = count.exists();
        drop(connection);
        follower.join().unwrap().unwrap();
        bar.kill().unwrap();
        bar.wait().unwrap();
        assert!(!early, "the pointer was in the middle");
        assert!(revealed, "the pointer was at the edge");
    }
}
