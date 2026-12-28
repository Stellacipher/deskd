//! What the battery does now.

use std::fs;
use std::path::Path;

use crate::battery::{self, DISCHARGING};

#[derive(Debug, PartialEq)]
pub struct State {
    percent: Option<i64>,
    status: String,
    /// Until it is empty or full, if that is known.
    minutes: Option<i64>,
    watts: Option<f64>,
}

/// None: there is no battery.
pub fn read(root: &Path) -> Option<State> {
    let battery = battery::find(root).ok()?;
    let first = |names: [&str; 2]| {
        let mut values = names.iter().map(|name| battery::number(&battery, name));
        values.find_map(Result::ok)
    };
    let status = battery::read(&battery, "status").unwrap_or_else(|_| "Unknown".into());
    // Idle, such as at the charge limit.
    let is_idle = ["Not charging", "Full", "Unknown"].contains(&status.as_str());
    let status = if is_idle && is_plugged_in(root) {
        "Plugged in".into()
    } else {
        status
    };
    let now = first(["energy_now", "charge_now"]);
    let full = first(["energy_full", "charge_full"]);
    let rate = first(["power_now", "current_now"]).filter(|rate| *rate > 0);
    let minutes = rate.and_then(|rate| match status.as_str() {
        DISCHARGING => Some(now? * 60 / rate),
        "Charging" => Some((full? - now?).max(0) * 60 / rate),
        _ => None,
    });
    // Others report current, which isn't watts.
    let power = battery::number(&battery, "power_now").ok();
    Some(State {
        percent: battery::number(&battery, "capacity").ok(),
        status,
        minutes,
        watts: power.filter(|power| *power > 0).map(|p| p as f64 / 1e6),
    })
}

fn is_plugged_in(root: &Path) -> bool {
    let supplies = fs::read_dir(root.join("sys/class/power_supply"));
    let supplies = supplies.into_iter().flatten().flatten();
    supplies
        .filter(|supply| {
            let name = supply.file_name();
            let name = name.to_string_lossy();
            name.starts_with("AC") || name.starts_with("ADP")
        })
        .any(|supply| battery::read(&supply.path(), "online").is_ok_and(|on| on == "1"))
}

/// Two lines: the charge, then the time left and the watts.
pub fn describe(state: Option<&State>) -> (String, String) {
    let Some(state) = state else {
        return ("No battery".into(), String::new());
    };
    let percent = state.percent.map(|percent| format!("{percent}%  "));
    let time = state.minutes.map(|minutes| {
        let end = if state.status == DISCHARGING {
            "left"
        } else {
            "to full"
        };
        format!("{}h {:02}m {end}", minutes / 60, minutes % 60)
    });
    let watts = state.watts.map(|watts| format!("{watts:.1} W"));
    let details: Vec<String> = time.into_iter().chain(watts).collect();
    (
        percent.unwrap_or_default() + &state.status,
        details.join("   "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines for a made-up battery.
    fn lines(online: &str, files: &[(&str, &str)]) -> [String; 2] {
        let root = tempfile::tempdir().unwrap();
        let supplies = root.path().join("sys/class/power_supply");
        for folder in ["AC", "BAT0"] {
            fs::create_dir_all(supplies.join(folder)).unwrap();
        }
        fs::write(supplies.join("AC/online"), online).unwrap();
        for (name, value) in files {
            fs::write(supplies.join("BAT0").join(name), format!("{value}\n")).unwrap();
        }
        let (charge, details) = describe(read(root.path()).as_ref());
        [charge, details]
    }

    #[test]
    fn discharging_and_charging() {
        let files = [
            ("status", "Discharging"),
            ("capacity", "50"),
            ("energy_now", "20000000"),
            ("energy_full", "40000000"),
            ("power_now", "8000000"),
        ];
        assert_eq!(
            lines("0", &files),
            ["50%  Discharging", "2h 30m left   8.0 W"]
        );
        let files = [
            ("status", "Charging"),
            ("capacity", "75"),
            ("energy_now", "30000000"),
            ("energy_full", "40000000"),
            ("power_now", "20000000"),
        ];
        assert_eq!(
            lines("1", &files),
            ["75%  Charging", "0h 30m to full   20.0 W"]
        );
    }

    #[test]
    fn idle_at_the_charge_limit() {
        let files = [
            ("status", "Not charging"),
            ("capacity", "80"),
            ("energy_now", "1"),
            ("energy_full", "2"),
            ("power_now", "0"),
        ];
        assert_eq!(lines("1", &files), ["80%  Plugged in", ""]);
        assert_eq!(lines("0", &files), ["80%  Not charging", ""]);
    }

    #[test]
    fn a_battery_that_reports_current_has_no_watts() {
        let files = [
            ("status", "Discharging"),
            ("capacity", "50"),
            ("charge_now", "2000000"),
            ("charge_full", "4000000"),
            ("current_now", "1000000"),
        ];
        assert_eq!(lines("0", &files), ["50%  Discharging", "2h 00m left"]);
    }

    #[test]
    fn no_battery() {
        let root = tempfile::tempdir().unwrap();
        let (charge, details) = describe(read(root.path()).as_ref());
        assert_eq!([charge.as_str(), details.as_str()], ["No battery", ""]);
    }
}
