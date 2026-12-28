use super::*;

struct Machine(tempfile::TempDir);

impl Machine {
    fn new(status: &str) -> Self {
        let machine = Self(tempfile::tempdir().unwrap());
        machine.write("sys/class/power_supply/BAT0/status", status);
        machine.write("sys/class/power_supply/BAT0/capacity", "50\n");
        machine.write("sys/class/power_supply/BAT0/power_now", "10004000\n");
        machine.cpu(0);
        machine
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.0.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn cpu(&self, user: u64) {
        self.write(
            "proc/stat",
            format!("cpu  {user} 10 20 1000 50 3 2 1 80 5\n"),
        );
    }

    fn process(&self, pid: i32, name: &str, ticks: u64) {
        self.write(
            &format!("proc/{pid}/stat"),
            format!("{pid} ({name}) S 1 0 0 0 0 0 0 0 0 0 {ticks} 5 0 0"),
        );
        self.write(&format!("proc/{pid}/cmdline"), name);
    }

    /// Take a sample, doing something in each wait. Returns the waits and the log.
    fn sample(&self, mut meanwhile: impl FnMut(usize)) -> (Vec<Duration>, String) {
        let mut waits = vec![];
        let folder = self.0.path().join("log");
        take(self.0.path(), &folder, |time, _| {
            waits.push(time);
            meanwhile(waits.len());
            time
        })
        .unwrap();
        let mut text = String::new();
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            assert_eq!(file.file_name().len(), "2026-12.jsonl".len());
            text += &fs::read_to_string(file.path()).unwrap();
        }
        (waits, text)
    }
}

#[test]
fn waits_for_timer_activity_to_settle() {
    let machine = Machine::new("Discharging\n");
    machine.process(7, "busy", 100);
    machine.process(8, "idle", 100);
    let hz = rustix::param::clock_ticks_per_second();
    let (waits, log) = machine.sample(|wait| {
        if wait == 2 {
            machine.process(7, "busy", 100 + hz / 2);
            machine.process(8, "idle", 100 + hz / 50);
            machine.process(9, "new", 100);
            machine.cpu(hz);
        }
    });
    assert_eq!(waits, [SETTLE, WINDOW]);
    let (time, rest) = log.split_once(",\"watts\"").unwrap();
    assert_eq!(
        rest,
        ":10.0,\"pct\":50,\"cpu_busy\":100.0,\"apps\":[{\"name\":\"busy\",\"cpu\":50.0,\"procs\":1}]}\n"
    );
    let time = time
        .strip_prefix("{\"ts\":\"")
        .unwrap()
        .strip_suffix('"')
        .unwrap();
    assert_eq!(time.len(), "2026-12-28T03:22:11".len());
}

#[test]
fn plugging_in_during_the_wait_cancels_the_sample() {
    let machine = Machine::new("Discharging");
    let (waits, log) =
        machine.sample(|_| machine.write("sys/class/power_supply/BAT0/status", "Charging"));
    assert_eq!((waits, log.as_str()), (vec![SETTLE], ""));
}

#[test]
fn no_wait_when_plugged_in() {
    assert_eq!(
        Machine::new("Charging").sample(|_| ()),
        (vec![], String::new())
    );
    let desktop = Machine(tempfile::tempdir().unwrap());
    assert_eq!(desktop.sample(|_| ()), (vec![], String::new()));
}

#[test]
fn batteries_without_a_power_file_have_current_and_voltage() {
    let machine = Machine::new("Discharging");
    let battery = machine.0.path().join("sys/class/power_supply/BAT0");
    fs::remove_file(battery.join("power_now")).unwrap();
    assert_eq!(watts(&battery), None);
    machine.write("sys/class/power_supply/BAT0/current_now", "2000000");
    machine.write("sys/class/power_supply/BAT0/voltage_now", "12000000");
    assert_eq!(watts(&battery), Some(24.0));
}

#[test]
fn guest_time_is_counted_once() {
    let machine = Machine::new("Discharging");
    machine.cpu(100);
    assert_eq!(snapshot(machine.0.path()).unwrap().busy, 136);
}

#[test]
fn process_names_may_hold_anything() {
    let machine = Machine::new("Discharging");
    let cut = &"abcdefghijklmné".as_bytes()[..15];
    for (pid, name) in [(42, cut), (43, b"a) S 9 (b")] {
        let line = [b"42 (", name, b") S 1 0 0 0 0 0 0 0 0 0 7 5 0 0"].concat();
        machine.write(&format!("proc/{pid}/stat"), line);
    }
    let processes = snapshot(machine.0.path()).unwrap().processes;
    assert_eq!(processes[&42].name, "abcdefghijklmn\u{fffd}");
    assert_eq!((processes[&42].parent, processes[&42].ticks), (1, 12));
    assert_eq!(processes[&43].name, "a) S 9 (b");
}
