//! The clock in the bar. The calendar itself is still a Python popup.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use deskd_core::field::{Field, Marker, Printer};
use deskd_core::paths::Paths;
use jiff::ZonedDateTime;

/// Show the time and date, active while the calendar is open.
pub fn run_clock(paths: &Paths) -> Result<()> {
    let calendar = Marker::new(paths, "calendar");
    let mut printer = Printer::default();
    loop {
        let now = SystemTime::now();
        let class = if calendar.is_there() {
            vec!["active"]
        } else {
            vec![]
        };
        printer.print(&Field {
            text: clock_text(&ZonedDateTime::now()),
            tooltip: None,
            class,
        })?;
        calendar.wait(next_minute(now))?;
    }
}

fn clock_text(now: &ZonedDateTime) -> String {
    now.strftime("%H:%M · %a %b %d").to_string()
}

/// Minutes start at the same moment in every time zone.
fn next_minute(now: SystemTime) -> SystemTime {
    let minutes = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 60;
    // A little late, so that the new minute has surely begun.
    UNIX_EPOCH + Duration::from_secs((minutes + 1) * 60) + Duration::from_millis(20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_the_next_minute() {
        let at = |ms| UNIX_EPOCH + Duration::from_millis(ms);
        assert_eq!(next_minute(at(59_999)), at(60_020));
        assert_eq!(next_minute(at(60_020)), at(120_020));
    }

    #[test]
    fn writes_the_time_like_before() {
        let now: ZonedDateTime = "2026-12-28T09:05:59.9[UTC]".parse().unwrap();
        assert_eq!(clock_text(&now), "09:05 · Mon Dec 28");
    }
}
