//! The CPU field in the bar.

use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use deskd_core::field::{Field, Printer};

use crate::stats::{self, Sensor};

const INTERVAL: Duration = Duration::from_secs(2);
const ICON: char = '\u{f2db}';

/// Show how busy and how warm the CPU is.
pub fn run_cpu() -> Result<()> {
    let root = Path::new("/");
    let sensor = Sensor::find(root);
    let mut printer = Printer::default();
    let mut before = stats::cpu_times(root)?;
    loop {
        thread::sleep(INTERVAL);
        let now = stats::cpu_times(root)?;
        let usage = stats::usage(before[0], now[0]).round() as u64;
        let degrees = sensor.as_ref().and_then(Sensor::degrees).unwrap_or(0);
        printer.print(&field(usage, degrees))?;
        before = now;
    }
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
}
