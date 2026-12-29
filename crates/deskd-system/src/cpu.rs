//! What the CPU menu shows.

use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Box, Grid, Label, Orientation, ProgressBar};
use deskd_ui::menu::Card;

use crate::menu::{Reading, Subject, SystemMenu, bar};
use crate::stats::{self, Process, Sensor, Times};

const COLUMNS: usize = 4;

pub type CpuMenu = SystemMenu<Cpu>;

pub struct Cpu {
    sensor: Option<Sensor>,
    cores: Vec<ProgressBar>,
    /// The use in between is what counts, so this keeps the last readings.
    before: RefCell<(Vec<Times>, Vec<Process>)>,
}

impl Subject for Cpu {
    type Data = (Vec<Times>, Vec<Process>);

    const NAME: &'static str = "cpu";
    const TITLE: &'static str = "CPU";
    const FIRST: Duration = Duration::from_millis(400);

    fn new(root: &Path) -> Self {
        let all = stats::cpu_times(root).unwrap_or_default();
        Self {
            sensor: Sensor::find(root),
            cores: all.iter().skip(1).map(|_| bar("sys-core-bar")).collect(),
            before: RefCell::default(),
        }
    }

    fn build(&self, card: &Card) {
        let grid = Grid::builder()
            .column_spacing(14)
            .row_spacing(5)
            .column_homogeneous(true)
            .build();
        for (number, bar) in self.cores.iter().enumerate() {
            let core = Box::new(Orientation::Horizontal, 6);
            let label = Label::builder()
                .label(number.to_string())
                .xalign(1.0)
                .width_chars(2)
                .build();
            label.add_css_class("sys-core");
            core.append(&label);
            core.append(bar);
            let (column, row) = ((number % COLUMNS) as i32, (number / COLUMNS) as i32);
            grid.attach(&core, column, row, 1, 1);
        }
        card.append(&grid);
    }

    fn read(root: &Path) -> Result<Self::Data> {
        Ok((stats::cpu_times(root)?, stats::processes(root)))
    }

    fn processes((_, processes): &Self::Data) -> &[Process] {
        processes
    }

    fn start(&self, now: Self::Data) -> Reading {
        // Starts over, so that nothing is averaged over the time it was closed.
        self.before.replace(now);
        self.cores.iter().for_each(|bar| bar.set_fraction(0.0));
        Reading {
            total: "…".into(),
            percent: 0.0,
            processes: vec![],
        }
    }

    fn update(&self, now: Self::Data) -> Reading {
        let (before, before_processes) = self.before.replace(now.clone());
        let (times, processes) = now;
        for (bar, (before, now)) in self.cores.iter().zip(before.iter().zip(&times).skip(1)) {
            bar.set_fraction(stats::usage(*before, *now) / 100.0);
        }
        // Empty if the first reading failed.
        let first = before.first().copied().unwrap_or(times[0]);
        let percent = stats::usage(first, times[0]);
        let ticks = times[0].total.saturating_sub(first.total);
        let degrees = self.sensor.as_ref().and_then(Sensor::degrees);
        let degrees = degrees.map(|degrees| format!("{degrees}°C   "));
        Reading {
            total: format!("{}{percent:.0}%", degrees.unwrap_or_default()),
            percent,
            processes: stats::process_usage(&before_processes, processes, ticks)
                .into_iter()
                .map(|(used, process)| (format!("{used:.1}%"), process))
                .collect(),
        }
    }
}
