use jiff::ToSpan;

use super::*;

const NOW: DateTime = DateTime::constant(2026, 12, 28, 12, 0, 0, 0);

/// Totals of samples of 60 W taken at these offsets in seconds, 12 hours ago.
fn totals_at(offsets: impl IntoIterator<Item = i64>) -> Totals {
    let start = NOW - 12.hours();
    let lines = offsets.into_iter().map(|offset| {
        format!(
            r#"{{"ts": "{}", "watts": 60, "cpu_busy": 100, "apps": [{{"name": "app", "cpu": 100, "procs": 1}}]}}"#,
            start + offset.seconds()
        )
    });
    totals_of(&lines.collect::<Vec<_>>().join("\n"))
}

fn totals_of(text: &str) -> Totals {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("2026-12.jsonl"), text).unwrap();
    fs::write(folder.path().join("notes.txt"), "not a log").unwrap();
    read(folder.path(), 7, NOW).unwrap()
}

#[test]
fn two_minute_gaps_count_in_full() {
    let totals = totals_at((0..=30).map(|n| n * 120));
    assert_eq!(totals.samples, 31);
    // 30 gaps of 2 Wh, plus 1 Wh for the first sample.
    assert!((totals.programs["app"].wh - 61.0).abs() < 1e-9);
    assert!(
        report(&totals, 7)
            .starts_with("Last 7 day(s): 31 samples ≈ 1.0h on battery, avg drain 60.0 W\n")
    );
}

#[test]
fn time_off_battery_is_not_counted() {
    assert!((totals_at([0, 60, 7200, 7260]).programs["app"].wh - 4.0).abs() < 1e-9);
}

#[test]
fn old_samples_and_broken_lines_are_left_out() {
    let totals = totals_of(concat!(
        r#"{"ts": "2026-12-01T00:00:00", "watts": 60, "cpu_busy": 1, "apps": []}"#,
        "\n{\"ts\": \"2026-12-28T0\n\0\0\0\n\n",
        // Before programs were added up, and without a reading of the power.
        r#"{"ts": "2026-12-28T01:00:00", "watts": 6.0, "pct": 50, "cpu_busy": 50.0, "procs": [{"comm": "old", "cpu": 25.0, "pid": 3}]}"#,
        "\n",
        r#"{"ts": "2026-12-28T01:01:00", "watts": null, "pct": null, "cpu_busy": 0.0, "apps": [{"name": "new", "cpu": 5.0, "procs": 2}]}"#,
        "\n",
    ));
    assert_eq!(totals.samples, 2);
    assert!((totals.programs["old"].wh - 0.05).abs() < 1e-9);
    assert_eq!(totals.programs["new"].wh, 0.0);
    assert_eq!(totals.programs["new"].processes, 2);
}

#[test]
fn no_log_is_not_a_mistake() {
    let folder = tempfile::tempdir().unwrap();
    let totals = read(&folder.path().join("none"), 7, NOW).unwrap();
    assert_eq!(
        report(&totals, 7),
        "No discharging samples in the last 7 day(s).\n"
    );
}

#[test]
fn months_before_the_period_are_not_read() {
    let folder = tempfile::tempdir().unwrap();
    let line = |day: &str| format!("{{\"ts\": \"{day}T12:00:00\", \"watts\": 6.0}}\n");
    fs::create_dir(folder.path().join("2026-10.jsonl")).unwrap(); // can't be read
    fs::write(folder.path().join("2026-11.jsonl"), line("2026-11-30")).unwrap();
    fs::write(folder.path().join("2026-12.jsonl"), line("2026-12-27")).unwrap();
    assert_eq!(read(folder.path(), 30, NOW).unwrap().samples, 2);
    assert_eq!(read(folder.path(), 7, NOW).unwrap().samples, 1);
}
