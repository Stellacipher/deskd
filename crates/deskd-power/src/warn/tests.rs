use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;

use anyhow::bail;

use super::*;

struct Machine {
    folder: tempfile::TempDir,
    calls: RefCell<Vec<String>>,
    /// The status after the wait, if it changes.
    later: Option<&'static str>,
    notify_works: bool,
    suspend_works: bool,
}

impl Machine {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("sys/class/power_supply/BAT0")).unwrap();
        Self {
            folder,
            calls: RefCell::default(),
            later: None,
            notify_works: true,
            suspend_works: true,
        }
    }

    fn set(&self, status: &str, capacity: &str) {
        let battery = self.folder.path().join("sys/class/power_supply/BAT0");
        fs::write(battery.join("status"), format!("{status}\n")).unwrap();
        fs::write(battery.join("capacity"), format!("{capacity}\n")).unwrap();
    }

    fn state(&self) -> PathBuf {
        self.folder.path().join("state")
    }

    fn try_check(&self) -> anyhow::Result<()> {
        check(self.folder.path(), &self.state(), self)
    }

    /// What happens at this charge while discharging.
    fn at(&self, capacity: u32) -> Vec<String> {
        self.set("Discharging", &capacity.to_string());
        self.try_check().unwrap();
        self.calls.take()
    }
}

impl Actions for Machine {
    fn notify(&self, urgency: &str, title: &str, text: &str) -> anyhow::Result<()> {
        self.calls
            .borrow_mut()
            .push(format!("{urgency}: {title}: {text}"));
        if !self.notify_works {
            bail!("no notifications");
        }
        Ok(())
    }

    fn wait(&self) {
        self.calls.borrow_mut().push("wait".into());
        if let Some(status) = self.later {
            self.set(status, "2");
        }
    }

    fn suspend(&self) -> anyhow::Result<()> {
        self.calls.borrow_mut().push("suspend".into());
        if !self.suspend_works {
            bail!("not now");
        }
        Ok(())
    }
}

const LAST: &str = "critical: Battery critically low: 2% — suspending shortly.";

#[test]
fn each_level_has_its_warning() {
    let low = |n| format!("normal: Battery low: {n}% remaining — consider plugging in.");
    let critical = |n| format!("critical: Battery critical: {n}% remaining — plug in now.");
    for (capacity, expected) in [
        (50, vec![]),
        (21, vec![]),
        (20, vec![low(20)]),
        (16, vec![low(16)]),
        (15, vec![low(15)]),
        (11, vec![low(11)]),
        (10, vec![critical(10)]),
        (8, vec![critical(8)]),
        (5, vec![critical(5)]),
        (3, vec![critical(3)]),
        (2, vec![LAST.into(), "wait".into(), "suspend".into()]),
    ] {
        assert_eq!(Machine::new().at(capacity), expected, "{capacity}%");
    }
    assert_eq!(Machine::new().at(0).last().unwrap(), "suspend");
}

#[test]
fn each_level_acts_once_while_discharging() {
    let machine = Machine::new();
    let acted: Vec<u32> = (0..=25)
        .rev()
        .filter(|capacity| !machine.at(*capacity).is_empty())
        .collect();
    assert_eq!(acted, [20, 15, 10, 5, 2]);
}

#[test]
fn charging_starts_over() {
    for status in ["Charging", "Full", "Not charging", "Unknown"] {
        let machine = Machine::new();
        assert_eq!(machine.at(18).len(), 1);
        machine.set(status, "18");
        machine.try_check().unwrap();
        assert!(machine.calls.take().is_empty() && !machine.state().exists());
        assert_eq!(machine.at(18).len(), 1, "{status}");
    }
}

#[test]
fn a_broken_state_file_does_not_silence_it() {
    for text in [&b""[..], b"x", b"-3", b"\xff"] {
        let machine = Machine::new();
        fs::write(machine.state(), text).unwrap();
        assert_eq!(machine.at(20).len(), 1, "{text:?}");
    }
}

#[test]
fn the_state_is_what_the_script_wrote() {
    let machine = Machine::new();
    machine.at(9);
    assert_eq!(fs::read_to_string(machine.state()).unwrap(), "10\n");
    fs::write(machine.state(), "5\n").unwrap();
    assert!(machine.at(5).is_empty());
}

#[test]
fn plugging_in_during_the_wait_cancels_the_suspend() {
    let machine = Machine {
        later: Some("Charging"),
        ..Machine::new()
    };
    assert_eq!(machine.at(2), [LAST, "wait"]);
    assert!(!machine.state().exists());
}

#[test]
fn a_failed_suspend_is_tried_again() {
    let machine = Machine {
        suspend_works: false,
        ..Machine::new()
    };
    machine.set("Discharging", "2");
    for _ in 0..2 {
        assert!(machine.try_check().is_err());
        assert_eq!(machine.calls.take().last().unwrap(), "suspend");
    }
}

#[test]
fn a_warning_that_nobody_saw_is_tried_again() {
    let mut machine = Machine {
        notify_works: false,
        ..Machine::new()
    };
    machine.set("Discharging", "9");
    for _ in 0..2 {
        assert!(machine.try_check().is_err());
        assert_eq!(machine.calls.take().len(), 1);
    }
    machine.notify_works = true;
    assert_eq!(machine.at(9).len(), 1);
    assert!(machine.at(9).is_empty());
}

#[test]
fn it_suspends_even_if_nothing_else_works() {
    let machine = Machine {
        notify_works: false,
        ..Machine::new()
    };
    fs::create_dir(machine.state()).unwrap(); // can't be read, written or removed
    assert_eq!(machine.at(2).last().unwrap(), "suspend");
}

#[test]
fn a_battery_that_cannot_be_read_is_an_error() {
    let machine = Machine::new();
    let battery = "sys/class/power_supply/BAT0";
    let message = |machine: &Machine| format!("{:#}", machine.try_check().unwrap_err());
    assert!(message(&machine).contains("BAT0/status"));
    machine.set("Discharging", "many");
    assert!(message(&machine).contains("many"));
    fs::remove_dir_all(machine.folder.path().join(battery)).unwrap();
    assert!(message(&machine).contains("no battery"));
    assert!(machine.calls.take().is_empty());
}
