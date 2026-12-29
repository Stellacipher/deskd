//! Readings from /proc and /sys. `root` is the folder that they are in.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

/// A process at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: i32,
    /// When it started, in ticks. A new process can get an old one's number, but not
    /// also its start.
    pub start: u64,
    pub name: String,
    /// The processor time it used so far.
    pub ticks: u64,
    /// In bytes.
    pub memory: u64,
}

impl Process {
    pub fn is_same(&self, other: &Self) -> bool {
        self.id() == other.id()
    }

    pub fn id(&self) -> (i32, u64) {
        (self.pid, self.start)
    }

    /// Read one from its `stat` file, with the letter of its state.
    pub fn parse(stat: &str) -> Option<(Self, char)> {
        // The name is in parentheses and can hold spaces and parentheses itself.
        let (start, rest) = stat.rsplit_once(") ")?;
        let (pid, name) = start.split_once(" (")?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
        let process = Self {
            pid: pid.parse().ok()?,
            start: number(19)?,
            name: name.to_owned(),
            ticks: number(11)? + number(12)?,
            memory: number(21)? * rustix::param::page_size() as u64,
        };
        Some((process, fields[0].chars().next()?))
    }
}

/// One of a process's files. Names in them can be any bytes.
pub fn process_file(root: &Path, pid: i32, name: &str) -> Option<String> {
    let bytes = fs::read(root.join("proc").join(pid.to_string()).join(name)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn processes(root: &Path) -> Vec<Process> {
    let entries = fs::read_dir(root.join("proc")).into_iter().flatten();
    entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            // It may have ended since.
            Some(Process::parse(&process_file(root, pid, "stat")?)?.0)
        })
        .collect()
}

/// The one that uses the most memory first.
pub fn largest_first(mut processes: Vec<Process>) -> Vec<Process> {
    processes.sort_by_key(|process| std::cmp::Reverse(process.memory));
    processes
}

/// How much of all cores each process used in between, in percent. The busiest first.
pub fn process_usage(before: &[Process], now: Vec<Process>, ticks: u64) -> Vec<(f64, Process)> {
    let old: HashMap<_, _> = before.iter().map(|p| (p.id(), p.ticks)).collect();
    let mut usage: Vec<(f64, Process)> = now
        .into_iter()
        .map(|process| {
            let since = old.get(&process.id()).copied().unwrap_or(0);
            let used = process.ticks.saturating_sub(since);
            (percent(used, ticks), process)
        })
        .collect();
    usage.sort_by(|(a, p), (b, q)| b.total_cmp(a).then(q.memory.cmp(&p.memory)));
    usage
}

fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64 * 100.0
    }
}

/// How long a core did anything, and nothing, since the start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Times {
    pub total: u64,
    pub idle: u64,
}

/// The times of all cores together, then those of each.
pub fn cpu_times(root: &Path) -> Result<Vec<Times>> {
    let text = fs::read_to_string(root.join("proc/stat")).context("/proc/stat")?;
    let times = parse_times(&text).unwrap_or_default();
    ensure!(
        !times.is_empty(),
        "/proc/stat looks different than expected"
    );
    Ok(times)
}

fn parse_times(text: &str) -> Option<Vec<Times>> {
    let lines = text.lines().take_while(|line| line.starts_with("cpu"));
    lines
        .map(|line| {
            // user nice system idle iowait irq softirq steal; the rest is part of these.
            let fields = line.split_whitespace().skip(1).take(8);
            let times: Vec<u64> = fields.map_while(|time| time.parse().ok()).collect();
            Some(Times {
                total: times.iter().sum(),
                idle: times.get(3)? + times.get(4)?,
            })
        })
        .collect()
}

/// How busy it was in between, in percent.
pub fn usage(before: Times, now: Times) -> f64 {
    let total = now.total.saturating_sub(before.total);
    // The kernel's count of waiting can go down.
    let idle = now.idle.saturating_sub(before.idle).min(total);
    percent(total - idle, total)
}

/// In bytes.
#[derive(Debug, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub cached: u64,
    pub swap: u64,
    pub swap_free: u64,
}

impl Memory {
    pub fn read(root: &Path) -> Result<Self> {
        let text = fs::read_to_string(root.join("proc/meminfo")).context("/proc/meminfo")?;
        Self::parse(&text).context("/proc/meminfo looks different than expected")
    }

    fn parse(text: &str) -> Option<Self> {
        let find = |name: &str| {
            let mut lines = text.lines();
            let value = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
            Some(value.trim().strip_suffix(" kB")?.parse::<u64>().ok()? * 1024)
        };
        Some(Self {
            total: find("MemTotal")?,
            available: find("MemAvailable")?,
            cached: find("Cached")?,
            swap: find("SwapTotal")?,
            swap_free: find("SwapFree")?,
        })
    }
}

/// Names of the processor's temperature sensor: AMD's, another driver for it, Intel's, and
/// that of many ARM boards. The first that is there counts.
const SENSORS: [&str; 4] = ["k10temp", "zenpower", "coretemp", "cpu_thermal"];

/// The processor's temperature sensor.
pub struct Sensor(PathBuf);

impl Sensor {
    /// Its number can change with every start, so this goes by name.
    pub fn find(root: &Path) -> Option<Self> {
        let sensors = fs::read_dir(root.join("sys/class/hwmon")).ok()?.flatten();
        let found = sensors.filter_map(|sensor| {
            let name = fs::read_to_string(sensor.path().join("name")).ok()?;
            let place = SENSORS.iter().position(|known| *known == name.trim())?;
            Some((place, sensor.path()))
        });
        Some(Self(found.min()?.1.join("temp1_input")))
    }

    pub fn degrees(&self) -> Option<u64> {
        let text = fs::read_to_string(&self.0).ok()?;
        Some(text.trim().parse::<u64>().ok()? / 1000)
    }
}

/// Bytes the way btop shows them: 647M, 1.6G.
pub fn size(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["B", "K", "M"] {
        if size < 1024.0 {
            return format!("{size:.0}{unit}");
        }
        size /= 1024.0;
    }
    if size < 1024.0 {
        format!("{size:.1}G")
    } else {
        format!("{:.1}T", size / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(pid: i32, name: &str, times: [u64; 2], start: u64, pages: u64) -> String {
        let mut fields = vec!["0".to_owned(); 50];
        fields[0] = "S".into();
        fields[11] = times[0].to_string();
        fields[12] = times[1].to_string();
        fields[19] = start.to_string();
        fields[21] = pages.to_string();
        format!("{pid} ({name}) {}\n", fields.join(" "))
    }

    fn process(pid: i32, start: u64, ticks: u64) -> Process {
        Process {
            pid,
            start,
            name: String::new(),
            ticks,
            memory: 0,
        }
    }

    #[test]
    fn names_can_hold_spaces_and_parentheses() {
        for name in ["Isolated Web Co", "(sd-pam)", "a) S (b"] {
            let (process, state) = Process::parse(&stat(42, name, [3, 4], 99, 2)).unwrap();
            assert_eq!((process.name.as_str(), state), (name, 'S'));
            assert_eq!((process.pid, process.start, process.ticks), (42, 99, 7));
            assert_eq!(process.memory, 2 * rustix::param::page_size() as u64);
        }
        assert_eq!(Process::parse("1 (cut"), None);
    }

    #[test]
    fn cpu_times_leave_out_guests() {
        let text = "cpu  1 2 3 4 5 6 7 8 90 90\ncpu0 1 0 0 1 0 0 0 0 0 0\nintr 5\n";
        let times = |total, idle| Times { total, idle };
        assert_eq!(parse_times(text).unwrap(), [times(36, 9), times(2, 1)]);
        assert_eq!(parse_times("cpu 1 2\n"), None);
    }

    #[test]
    fn usage_is_the_share_that_was_not_idle() {
        let times = |total, idle| Times { total, idle };
        assert_eq!(usage(times(100, 50), times(200, 125)), 25.0);
        assert_eq!(usage(times(100, 50), times(100, 50)), 0.0);
        assert_eq!(usage(times(200, 125), times(100, 50)), 0.0);
    }

    #[test]
    fn processes_are_busiest_first() {
        let before = [process(1, 1, 10), process(2, 1, 10)];
        let now = vec![process(1, 1, 15), process(2, 1, 30)];
        let found = process_usage(&before, now, 100);
        let found: Vec<_> = found.iter().map(|(used, p)| (*used, p.pid)).collect();
        assert_eq!(found, [(20.0, 2), (5.0, 1)]);
        // Another process that got the same number starts from zero.
        let found = process_usage(&[process(1, 1, 500)], vec![process(1, 9, 5)], 100);
        assert_eq!(found[0].0, 5.0);
        let found = process_usage(&before, before.to_vec(), 0);
        assert_eq!(found[0].0, 0.0);
    }

    #[test]
    fn processes_are_largest_first() {
        let sized = |pid, memory| Process {
            memory,
            ..process(pid, 1, 0)
        };
        let found = largest_first(vec![sized(1, 20), sized(2, 700), sized(3, 30)]);
        let found: Vec<_> = found.iter().map(|process| process.pid).collect();
        assert_eq!(found, [2, 3, 1]);
    }

    #[test]
    fn memory_is_in_bytes() {
        let text = "MemTotal:  9 kB\nMemAvailable: 4 kB\nSwapCached: 7 kB\nCached: 2 kB\n\
                    SwapTotal: 1 kB\nSwapFree: 0 kB\nHugePages_Total: 7\n";
        let memory = Memory::parse(text).unwrap();
        assert_eq!((memory.total, memory.cached), (9216, 2048));
        assert_eq!(Memory::parse("MemTotal: 9 kB\n"), None);
    }

    #[test]
    fn sizes_have_units() {
        let gib = 1024.0 * 1024.0 * 1024.0;
        assert_eq!(size(0), "0B");
        assert_eq!(size(647 * 1024 * 1024), "647M");
        assert_eq!(size((1.6 * gib) as u64), "1.6G");
        assert_eq!(size((2048.0 * gib) as u64), "2.0T");
    }

    #[test]
    fn finds_the_sensor_by_name() {
        let root = tempfile::tempdir().unwrap();
        assert!(Sensor::find(root.path()).is_none());
        let add = |number: u32, name: &str| {
            let folder = root.path().join(format!("sys/class/hwmon/hwmon{number}"));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("name"), format!("{name}\n")).unwrap();
            fs::write(folder.join("temp1_input"), format!("{number}7500\n")).unwrap();
        };
        let degrees = || Sensor::find(root.path()).and_then(|sensor| sensor.degrees());
        add(1, "nvme");
        assert_eq!(degrees(), None);
        for name in ["k10temp", "zenpower", "coretemp", "cpu_thermal"] {
            add(2, name);
            assert_eq!(degrees(), Some(27), "{name}");
        }
        // The processor's own wins over the board's.
        add(3, "k10temp");
        assert_eq!(degrees(), Some(37));
    }
}
