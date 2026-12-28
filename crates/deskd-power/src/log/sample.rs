//! Measures which programs are busy.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use deskd_core::paths::Paths;
use jiff::ZonedDateTime;
use serde::Serialize;

use super::program::{Names, Process};
use crate::battery;

/// The minute timers wake up other programs too, and that short time would count as if it
/// lasted the whole minute.
const SETTLE: Duration = Duration::from_secs(3);
const WINDOW: Duration = Duration::from_secs(1);
/// In percent of one core. Programs below aren't noted.
pub(super) const CPU_MIN: f64 = 5.0;
const MOST_PROGRAMS: usize = 12;

#[derive(Serialize)]
struct Entry {
    ts: String,
    watts: Option<f64>,
    pct: Option<i64>,
    cpu_busy: f64,
    apps: Vec<App>,
}

#[derive(Serialize)]
struct App {
    name: String,
    cpu: f64,
    procs: u32,
}

/// Add a sample to the log if the battery is discharging; run every minute by a timer.
pub fn run_once(paths: &Paths) -> Result<()> {
    take(&paths.root, &super::folder(paths), |time, since| {
        thread::sleep(time);
        since.elapsed()
    })
}

/// `wait` returns how much time passed since the given moment.
fn take(
    root: &Path,
    folder: &Path,
    mut wait: impl FnMut(Duration, Instant) -> Duration,
) -> Result<()> {
    // A computer without a battery has nothing to note.
    let Ok(battery) = battery::find(root) else {
        return Ok(());
    };
    let discharging =
        || battery::read(&battery, "status").is_ok_and(|status| status == battery::DISCHARGING);
    if !discharging() {
        return Ok(());
    }
    wait(SETTLE, Instant::now());
    if !discharging() {
        return Ok(());
    }
    let start = Instant::now();
    let before = snapshot(root)?;
    let window = wait(WINDOW, start).as_secs_f64();
    let after = snapshot(root)?;
    let hz = rustix::param::clock_ticks_per_second();
    let percent = |ticks: u64| ticks as f64 / hz as f64 / window * 100.0;

    let names = Names::new(root, &after.processes);
    let mut programs: BTreeMap<String, (u64, u32)> = BTreeMap::new();
    for (pid, process) in &after.processes {
        // Without an earlier reading of the same process there is nothing to compare.
        let Some(earlier) = before.processes.get(pid) else {
            continue;
        };
        let ticks = process.ticks.saturating_sub(earlier.ticks);
        if earlier.name == process.name && ticks > 0 {
            let program = programs.entry(names.program(*pid)).or_default();
            program.0 += ticks;
            program.1 += 1;
        }
    }
    let mut apps: Vec<App> = programs
        .into_iter()
        .filter(|(_, (ticks, _))| percent(*ticks) >= CPU_MIN)
        .map(|(name, (ticks, procs))| App {
            name,
            cpu: round(percent(ticks), 10.0),
            procs,
        })
        .collect();
    apps.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    apps.truncate(MOST_PROGRAMS);

    let now = ZonedDateTime::now();
    let entry = Entry {
        ts: now.strftime("%Y-%m-%dT%H:%M:%S").to_string(),
        watts: watts(&battery).map(|watts| round(watts, 100.0)),
        pct: battery::number(&battery, "capacity").ok(),
        cpu_busy: round(percent(after.busy.saturating_sub(before.busy)), 10.0),
        apps,
    };
    let line = serde_json::to_string(&entry)? + "\n";
    fs::create_dir_all(folder).with_context(|| folder.display().to_string())?;
    let file = folder.join(now.strftime("%Y-%m.jsonl").to_string());
    File::options()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut log| log.write_all(line.as_bytes()))
        .with_context(|| file.display().to_string())
}

fn round(value: f64, parts: f64) -> f64 {
    (value * parts).round() / parts
}

fn watts(battery: &Path) -> Option<f64> {
    let read = |name| battery::number(battery, name).ok().map(|n| n as f64);
    // Some batteries have current and voltage instead.
    read("power_now")
        .map(|power| power / 1e6)
        .or_else(|| Some(read("current_now")? * read("voltage_now")? / 1e12))
}

struct Snapshot {
    processes: HashMap<i32, Process>,
    /// The time all cores together did something.
    busy: u64,
}

fn snapshot(root: &Path) -> Result<Snapshot> {
    let proc = root.join("proc");
    let entries = fs::read_dir(&proc).with_context(|| proc.display().to_string())?;
    let processes = entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read(entry.path().join("stat")).ok()?;
            Some((pid, parse_process(&String::from_utf8_lossy(&stat))?))
        })
        .collect();
    let stat = fs::read_to_string(proc.join("stat")).context("/proc/stat")?;
    let busy = parse_busy(&stat).context("/proc/stat looks different than expected")?;
    Ok(Snapshot { processes, busy })
}

fn parse_process(stat: &str) -> Option<Process> {
    // The name may hold spaces and parentheses itself.
    let (start, rest) = stat.rsplit_once(") ")?;
    let (_, name) = start.split_once('(')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let ticks = |index: usize| fields.get(index)?.parse::<u64>().ok();
    Some(Process {
        name: name.to_owned(),
        parent: fields.get(1)?.parse().ok()?,
        ticks: ticks(11)? + ticks(12)?,
    })
}

fn parse_busy(stat: &str) -> Option<u64> {
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    // user nice system idle iowait irq softirq steal; the rest is part of these.
    let times: Vec<u64> = line
        .split_whitespace()
        .take(8)
        .map_while(|time| time.parse().ok())
        .collect();
    Some(times.iter().sum::<u64>() - times.get(3)? - times.get(4)?)
}

#[cfg(test)]
mod tests;
