//! Adds up the log.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result};
use deskd_core::paths::Paths;
use jiff::civil::DateTime;
use jiff::{ToSpan, ZonedDateTime};
use serde::Deserialize;

use super::MONTH;
use super::sample::CPU_MIN;

/// The time between two samples, in seconds.
const PERIOD: f64 = 60.0;
/// After a longer gap the battery wasn't in use.
const LONGEST_GAP: f64 = 150.0;
const REPORT_ROWS: usize = 30;

#[derive(Default)]
pub struct Totals {
    pub samples: u32,
    pub hours: f64,
    pub average_watts: f64,
    pub programs: BTreeMap<String, Program>,
}

/// Sums over all samples in which the program was busy.
#[derive(Default)]
pub struct Program {
    pub samples: u32,
    pub cpu: f64,
    pub watts: f64,
    /// Its estimated part of the energy.
    pub wh: f64,
    pub processes: u32,
}

#[derive(Deserialize)]
struct Entry {
    ts: DateTime,
    watts: Option<f64>,
    cpu_busy: Option<f64>,
    #[serde(default)]
    apps: Vec<App>,
    /// Older entries hold single processes.
    #[serde(default)]
    procs: Vec<App>,
}

#[derive(Deserialize)]
struct App {
    #[serde(alias = "comm")]
    name: String,
    cpu: f64,
    #[serde(default = "one")]
    procs: u32,
}

fn one() -> u32 {
    1
}

/// Add up the last days.
pub fn of_last(paths: &Paths, days: u32) -> Result<Totals> {
    read(&super::folder(paths), days, ZonedDateTime::now().datetime())
}

/// The totals as text.
pub fn print(paths: &Paths, days: u32) -> Result<()> {
    print!("{}", report(&of_last(paths, days)?, days));
    Ok(())
}

fn read(folder: &Path, days: u32, now: DateTime) -> Result<Totals> {
    let start = now.saturating_sub(i64::from(days).days());
    let first = start.strftime(MONTH).to_string();
    let mut totals = Totals::default();
    let mut watts_sum = 0.0;
    let mut previous: Option<DateTime> = None;
    let files = files(folder).with_context(|| folder.display().to_string())?;
    let is_early = |file: &PathBuf| file.file_name().is_some_and(|name| name < first.as_str());
    for file in files.into_iter().filter(|file| !is_early(file)) {
        let text = fs::read(&file).with_context(|| file.display().to_string())?;
        for line in String::from_utf8_lossy(&text).lines() {
            let Ok(entry) = serde_json::from_str::<Entry>(line) else {
                continue; // cut off when the power went
            };
            // Each sample stands for the time since the one before.
            let gap = previous.map_or(0.0, |previous| {
                entry.ts.duration_since(previous).as_secs_f64()
            });
            previous = Some(entry.ts);
            if entry.ts < start {
                continue;
            }
            let gap = if gap > 0.0 && gap <= LONGEST_GAP {
                gap
            } else {
                PERIOD
            };
            let watts = entry.watts.unwrap_or(0.0);
            totals.samples += 1;
            totals.hours += gap / 3600.0;
            watts_sum += watts;
            let busy = entry.cpu_busy.unwrap_or(0.0).max(1e-9);
            let apps = if entry.apps.is_empty() {
                entry.procs
            } else {
                entry.apps
            };
            for app in apps {
                let program = totals.programs.entry(app.name).or_default();
                program.samples += 1;
                program.cpu += app.cpu;
                program.watts += watts;
                program.wh += watts * (app.cpu / busy).min(1.0) * gap / 3600.0;
                program.processes += app.procs;
            }
        }
    }
    totals.average_watts = watts_sum / f64::from(totals.samples.max(1));
    Ok(totals)
}

/// The log's files, oldest first.
fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(vec![]),
        entries => entries?,
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "jsonl"))
        .collect();
    files.sort();
    Ok(files)
}

fn report(totals: &Totals, days: u32) -> String {
    if totals.samples == 0 {
        return format!("No discharging samples in the last {days} day(s).\n");
    }
    let mut text = format!(
        "Last {days} day(s): {} samples ≈ {:.1}h on battery, avg drain {:.1} W\n",
        totals.samples, totals.hours, totals.average_watts
    );
    let _ = writeln!(
        text,
        "{:<22} {:>6} {:>5} {:>9} {:>7} {:>7}",
        "PROGRAM", "SEEN", "PROCS", "AVG CPU%", "AVG W", "EST Wh"
    );
    let mut programs: Vec<_> = totals.programs.iter().collect();
    programs.sort_by(|(_, a), (_, b)| b.wh.total_cmp(&a.wh));
    for (name, program) in programs.into_iter().take(REPORT_ROWS) {
        let samples = f64::from(program.samples);
        let _ = writeln!(
            text,
            "{:<22} {:>6} {:>5.1} {:>9.1} {:>7.1} {:>7.2}",
            name.chars().take(22).collect::<String>(),
            program.samples,
            f64::from(program.processes) / samples,
            program.cpu / samples,
            program.watts / samples,
            program.wh
        );
    }
    let _ = writeln!(
        text,
        "\nSEEN = samples where the program exceeded {CPU_MIN:.0}% CPU across all its \
         processes. PROCS = average number of its processes using CPU. EST Wh = drain \
         wattage attributed by CPU share — an estimate; it ignores GPU/network/display costs."
    );
    text
}

#[cfg(test)]
mod tests;
