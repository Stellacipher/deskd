//! The CPU field in the bar.

use std::path::PathBuf;
use std::time::Duration;
use std::{fs, thread};

use anyhow::{Context, Result};
use deskd_core::field::{Field, Printer};

const INTERVAL: Duration = Duration::from_secs(2);
const ICON: char = '\u{f2db}';

/// Show how busy and how warm the CPU is.
pub fn run_cpu() -> Result<()> {
    let sensor = temperature_sensor();
    let mut printer = Printer::default();
    let mut before = read_times()?;
    loop {
        thread::sleep(INTERVAL);
        let now = read_times()?;
        let degrees = sensor.as_ref().and_then(read_number).unwrap_or(0) / 1000;
        printer.print(&field(usage(before, now), degrees))?;
        before = now;
    }
}

/// How long the CPU did anything, and nothing, since the start.
#[derive(Clone, Copy)]
struct Times {
    total: u64,
    idle: u64,
}

fn read_times() -> Result<Times> {
    let text = fs::read_to_string("/proc/stat").context("/proc/stat")?;
    parse_times(&text).context("/proc/stat looks different than expected")
}

fn parse_times(text: &str) -> Option<Times> {
    // user nice system idle iowait irq softirq steal; the rest is part of these.
    let line = text.lines().next()?.strip_prefix("cpu ")?;
    let times: Vec<u64> = line
        .split_whitespace()
        .take(8)
        .map_while(|t| t.parse().ok())
        .collect();
    Some(Times {
        total: times.iter().sum(),
        idle: times.get(3)? + times.get(4)?,
    })
}

/// How busy the CPU was in between, in percent.
fn usage(before: Times, now: Times) -> u64 {
    let total = now.total.saturating_sub(before.total);
    // The kernel's count of waiting can go down.
    let idle = now.idle.saturating_sub(before.idle).min(total);
    ((total - idle) * 100 + total / 2)
        .checked_div(total)
        .unwrap_or(0)
}

/// AMD's sensor. Its number can change with every start, so this goes by name.
fn temperature_sensor() -> Option<PathBuf> {
    let sensors = fs::read_dir("/sys/class/hwmon").ok()?.flatten();
    let found = sensors.map(|sensor| sensor.path()).find(|sensor| {
        fs::read_to_string(sensor.join("name")).is_ok_and(|name| name.trim() == "k10temp")
    });
    Some(found?.join("temp1_input"))
}

fn read_number(file: &PathBuf) -> Option<u64> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

fn field(usage: u64, degrees: u64) -> Field {
    let level =
        |value: u64, limits: [u64; 4]| limits.iter().filter(|limit| value >= **limit).count();
    let level = level(usage, [35, 50, 75, 90]).max(level(degrees, [60, 70, 80, 90]));
    Field {
        text: format!("{usage}% {degrees}°C {ICON}"),
        tooltip: Some(format!("CPU usage: {usage}%\nCPU temp: {degrees}°C")),
        class: vec![["normal", "mild", "warm", "hot", "critical"][level]],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_and_temperature_pick_a_class() {
        for (usage, degrees, class) in [
            (34, 59, "normal"),
            (35, 0, "mild"),
            (0, 60, "mild"),
            (50, 60, "warm"),
            (10, 80, "hot"),
            (90, 0, "critical"),
            (0, 95, "critical"),
        ] {
            assert_eq!(field(usage, degrees).class, [class], "{usage}% {degrees}°C");
        }
    }

    #[test]
    fn usage_is_the_share_that_was_not_idle() {
        let before = parse_times("cpu  100 0 0 800 100 0 0 0 0 0\ncpu0 1\n").unwrap();
        let now = parse_times("cpu  150 0 0 940 110 0 0 0 7 7\n").unwrap();
        assert_eq!(usage(before, now), 25);
        assert_eq!(usage(now, now), 0);
        assert_eq!(usage(now, before), 0);
    }
}
