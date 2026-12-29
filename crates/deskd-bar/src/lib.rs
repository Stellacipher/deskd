//! Shows the bar over a fullscreen window while the pointer is at the top edge.
//!
//! Waybar covers fullscreen windows, so it has to be hidden while there is one. The
//! pointer is only looked at during that time.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fs, thread};

use deskd_core::hypr::{Bar, Hypr, Screen};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;

/// Hyprland's events after which there may be a fullscreen window, or none any more.
/// deskd sends "custom" when the reveal is turned on or off.
/// The bar can also move, or be another one.
const EVENTS: [&[u8]; 13] = [
    b"fullscreen",
    b"workspace",
    b"workspacev2",
    b"focusedmon",
    b"activewindowv2",
    b"closewindow",
    b"movewindowv2",
    b"custom",
    b"openlayer",
    b"closelayer",
    b"monitoraddedv2",
    b"monitorremoved",
    b"configreloaded",
];
/// How often to look at the pointer.
const LOOK: Duration = Duration::from_millis(100);
/// How long the places of the bars count during that, if no event says that they changed.
const FRESH: Duration = Duration::from_secs(2);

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
    let mut desktop = Desktop::read(hypr)?;
    loop {
        let reveal = REVEAL.load(Ordering::Relaxed);
        // The pointer matters only then.
        let is_edge_watched = desktop.fullscreen && reveal;
        let pointer = if is_edge_watched {
            Some(pointer(hypr)?)
        } else {
            None
        };
        let mut is_changing = false;
        if let Some((bar, height)) = desktop.bar(pointer) {
            let wanted = should_show(Situation {
                fullscreen: desktop.fullscreen,
                reveal,
                visible: bar.visible,
                pointer: height,
                bottom: bar.bottom,
            });
            if signals.needed(bar.visible, wanted, Instant::now()) {
                toggle(bar.pid);
            }
            is_changing = wanted != bar.visible;
        }
        let next = (is_changing || is_edge_watched).then(|| Instant::now() + LOOK);
        match wait(&mut events, &mut unfinished, next)? {
            None => return Ok(()),
            Some(is_new) => {
                if is_new || is_changing || desktop.read.elapsed() >= FRESH {
                    desktop = Desktop::read(hypr)?;
                }
            }
        }
    }
}

/// Wait for an event of interest, or until a time. Returns whether one came, or None once
/// Hyprland is gone.
fn wait(
    events: &mut UnixStream,
    unfinished: &mut Vec<u8>,
    until: Option<Instant>,
) -> io::Result<Option<bool>> {
    loop {
        let left = until.map(|until| until.saturating_duration_since(Instant::now()));
        let time = left.map(|left| left.try_into().expect("a short time"));
        let mut wait = [PollFd::new(&*events, PollFlags::IN)];
        let ready = rustix::io::retry_on_intr(|| poll(&mut wait, time.as_ref()))?;
        if ready > 0 {
            match read_events(events, unfinished)? {
                Some(false) => {}
                other => return Ok(other),
            }
        }
        // Also if other events keep coming.
        if left.is_some_and(|left| ready == 0 || left.is_zero()) {
            return Ok(Some(false));
        }
    }
}

/// The screens and their bars, which are read again only when they may have changed.
struct Desktop {
    read: Instant,
    layers: Value,
    screens: Vec<Screen>,
    fullscreen: bool,
}

impl Desktop {
    fn read(hypr: &Hypr) -> io::Result<Self> {
        let screens = hypr.screens()?;
        Ok(Self {
            read: Instant::now(),
            layers: hypr.query("layers")?,
            fullscreen: is_fullscreen(hypr, &screens)?,
            screens,
        })
    }

    /// The bar on the screen that has the pointer, or else on any, and the pointer's height.
    /// Both are measured from the top of that screen.
    fn bar(&self, pointer: Option<(i32, i32)>) -> Option<(Bar, i32)> {
        let has_pointer = |screen: &Screen| pointer.is_some_and(|(x, y)| screen.contains(x, y));
        let mut screens: Vec<&Screen> = self.screens.iter().collect();
        screens.sort_by_key(|screen| !has_pointer(screen));
        screens.into_iter().find_map(|screen| {
            let mut bar = Bar::on(&self.layers, &screen.name)?;
            bar.bottom -= screen.y;
            let height = pointer.filter(|_| has_pointer(screen));
            Some((bar, height.map_or(i32::MAX, |(_, y)| y - screen.y)))
        })
    }
}

/// Whether any screen shows a fullscreen window. One signal reaches the bars on all.
fn is_fullscreen(hypr: &Hypr, screens: &[Screen]) -> io::Result<bool> {
    let workspaces = hypr.query("workspaces")?;
    let mut workspaces = workspaces.as_array().into_iter().flatten();
    Ok(workspaces.any(|workspace| {
        let id = workspace["id"].as_i64();
        let is_shown = id.is_some() && screens.iter().any(|screen| screen.workspace == id);
        is_shown && workspace["hasfullscreen"] == true
    }))
}

fn pointer(hypr: &Hypr) -> io::Result<(i32, i32)> {
    let position = hypr.query("cursorpos")?;
    let at = |key: &str| i32::try_from(position[key].as_i64()?).ok();
    let place = at("x").zip(at("y"));
    place.ok_or_else(|| io::Error::other("no pointer position"))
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
                        "width": 1280, "height": 800, "scale": 1.0, "transform": 0,
                        "activeWorkspace": {"id": 7}})
                };
                let reply = match &buffer[..length] {
                    b"j/layers" => serde_json::json!({"A": layer(2), "B": layer(802)}),
                    b"j/workspaces" => serde_json::json!([{"id": 7, "hasfullscreen": true}]),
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

    /// A Hyprland with two screens, which show the workspaces 1 and 2. The second has the
    /// focus and the pointer, away from the edge. Returns what it was asked.
    fn two_screens(
        folder: &std::path::Path,
        visible: bool,
        fullscreen: i64,
    ) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
        use std::io::Write;
        let listener = std::os::unix::net::UnixListener::bind(folder.join(".socket.sock"));
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let requests = asked.clone();
        thread::spawn(move || {
            for mut stream in listener.unwrap().incoming().map_while(Result::ok) {
                let mut buffer = [0; 99];
                let length = stream.read(&mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..length]).into_owned();
                let level = if visible { "2" } else { "1" };
                // No process has this number, so nothing gets a signal.
                let layers = serde_json::json!({"levels": {level: [
                    {"namespace": "waybar", "pid": i32::MAX, "y": 0, "h": 30}]}});
                let screen = |name: &str, x: i64, id: i64| {
                    serde_json::json!({"name": name, "focused": id == 2, "x": x, "y": 0,
                        "width": 1000, "height": 800, "scale": 1.0, "transform": 0,
                        "activeWorkspace": {"id": id}})
                };
                let workspace =
                    |id: i64| serde_json::json!({"id": id, "hasfullscreen": id == fullscreen});
                let reply = match request.as_str() {
                    "j/layers" => serde_json::json!({"A": layers, "B": layers}),
                    "j/workspaces" => serde_json::json!([1, 2, 3].map(workspace)),
                    "j/cursorpos" => serde_json::json!({"x": 1500, "y": 400}),
                    _ => serde_json::json!([screen("A", 0, 1), screen("B", 1000, 2)]),
                };
                requests.lock().unwrap().push(request);
                stream.write_all(reply.to_string().as_bytes()).unwrap();
            }
        });
        asked
    }

    #[test]
    fn a_fullscreen_window_on_any_screen_counts() {
        for (workspace, expected) in [(1, true), (2, true), (3, false)] {
            let folder = tempfile::tempdir().unwrap();
            two_screens(folder.path(), true, workspace);
            let hypr = Hypr::at(folder.path().to_owned());
            let screens = hypr.screens().unwrap();
            let found = is_fullscreen(&hypr, &screens).unwrap();
            assert_eq!(found, expected, "{workspace}");
        }
    }

    /// What Hyprland was asked during a second, in which a title changes all the time.
    fn asked_in_a_second(visible: bool, fullscreen: i64) -> Vec<String> {
        use std::io::Write;
        let folder = tempfile::tempdir().unwrap();
        let events = folder.path().join(".socket2.sock");
        let events = std::os::unix::net::UnixListener::bind(events).unwrap();
        let asked = two_screens(folder.path(), visible, fullscreen);
        let hypr = Hypr::at(folder.path().to_owned());
        let follower = thread::spawn(move || follow(&hypr));
        let (mut connection, _) = events.accept().unwrap();
        thread::sleep(Duration::from_millis(300));
        asked.lock().unwrap().clear();
        for _ in 0..100 {
            connection.write_all(b"windowtitle>>x\n").unwrap();
            thread::sleep(Duration::from_millis(10));
        }
        let asked = asked.lock().unwrap().clone();
        drop(connection);
        follower.join().unwrap().unwrap();
        asked
    }

    #[test]
    fn asks_nothing_without_a_fullscreen_window() {
        assert_eq!(asked_in_a_second(true, 3), Vec::<String>::new());
    }

    #[test]
    fn asks_mostly_for_the_pointer_while_there_is_one() {
        let asked = asked_in_a_second(false, 2);
        let pointer = asked.iter().filter(|what| *what == "j/cursorpos").count();
        assert!((4..=11).contains(&pointer), "{pointer}");
        assert!(asked.len() - pointer <= 3, "{asked:?}");
    }
}
