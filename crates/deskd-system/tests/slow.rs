use std::process::Command;
use std::time::{Duration, Instant};
use std::{fs, thread};

use deskd_system::MemoryMenu;
use deskd_testing::Desk;

mod common;
use common::rows;

/// Reading thousands of processes takes a while, which must not hold up drawing.
#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn a_slow_reading() {
    let desk = Desk::new();
    desk.write(
        "root/proc/meminfo",
        "MemTotal: 9 kB\nMemAvailable: 5 kB\nCached: 1 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
    );
    let zeros = "0 ".repeat(17);
    desk.write(
        "root/proc/7/stat",
        format!("7 (python3) S {zeros} 5 0 9 {zeros}\n"),
    );
    // Whoever reads it waits until something is written.
    let command = desk.path("root/proc/7/cmdline");
    let made = Command::new("mkfifo").arg(&command).status();
    assert!(made.unwrap().success());
    desk.add::<MemoryMenu>();
    let writer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(700));
        fs::write(&command, "python3\0/x/needle.py\0").unwrap();
        fs::remove_file(&command).unwrap();
    });
    let start = Instant::now();
    assert!(desk.host.open("memory"));
    assert!(start.elapsed() < Duration::from_millis(400), "it waited");
    desk.wait("the process", || desk.shows("needle.py (python3)"));
    writer.join().unwrap();

    // Its command can't be read again, and needn't be.
    desk.type_text("needle");
    assert_eq!(rows(&desk), 1);
    desk.idle(Duration::from_millis(2300));
    assert_eq!(rows(&desk), 1, "also with the next reading");
    desk.type_text("x");
    assert!(desk.shows("Nothing found"));
}
