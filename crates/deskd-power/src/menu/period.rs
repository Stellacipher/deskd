//! Which days of the battery log both menus show, and what is in them.

use std::cell::Cell;
use std::rc::Rc;

use anyhow::Result;
use deskd_core::paths::Paths;
use deskd_core::text::clean;
use deskd_ui::jobs::Newest;
use deskd_ui::rows::Row;

use crate::log::is_recording;
use crate::log::totals::{self, Totals};

const PERIODS: [(u32, &str); 3] = [(1, "Last day"), (7, "Last 7 days"), (30, "Last 30 days")];

thread_local! {
    /// In days. The same in both menus.
    static SHOWN: Cell<u32> = const { Cell::new(7) };
}

/// What a program used.
#[derive(Debug, PartialEq)]
pub struct Program {
    pub name: String,
    pub wh: f64,
    /// Its part of all energy, from 0 to 1.
    pub share: f64,
    /// In percent of one core, while it was busy.
    pub cpu: f64,
    pub hours: f64,
}

pub struct Usage {
    pub summary: String,
    pub is_recording: bool,
    /// The one that used the most is first.
    pub programs: Vec<Program>,
}

impl Usage {
    fn new(totals: Totals, is_recording: bool) -> Self {
        if totals.samples == 0 {
            let summary = if is_recording {
                "Not used on battery"
            } else {
                "Recording is off"
            };
            return Self::empty(summary.into(), is_recording);
        }
        let drained = totals.hours * totals.average_watts;
        let samples = f64::from(totals.samples);
        let mut programs: Vec<Program> = totals
            .programs
            .into_iter()
            .map(|(name, program)| {
                let seen = f64::from(program.samples);
                Program {
                    name: clean(&name),
                    wh: program.wh,
                    share: if drained > 0.0 {
                        (program.wh / drained).min(1.0)
                    } else {
                        0.0
                    },
                    cpu: program.cpu / seen,
                    hours: totals.hours * seen / samples,
                }
            })
            .collect();
        programs.sort_by(|a, b| b.wh.total_cmp(&a.wh));
        let summary = format!(
            "{:.1} h on battery, {:.1} W on average",
            totals.hours, totals.average_watts
        );
        Self {
            summary,
            is_recording,
            programs,
        }
    }

    fn empty(summary: String, is_recording: bool) -> Self {
        Self {
            summary,
            is_recording,
            programs: vec![],
        }
    }
}

/// The log, and whether it goes on.
type Reading = (Result<Totals>, bool);

/// The row that chooses the period, and shows what was used in it.
pub struct Period {
    pub row: Row,
    paths: Paths,
    reader: Rc<Newest<(Paths, u32), Reading>>,
}

impl Period {
    /// `show` gets what was used in each period that is chosen.
    pub fn new(paths: &Paths, show: impl Fn(Usage) + 'static) -> Rc<Self> {
        let reader = Newest::new(
            |(paths, days): (Paths, u32)| (totals::of_last(&paths, days), is_recording()),
            move |(totals, is_recording)| {
                show(match totals {
                    Ok(totals) => Usage::new(totals, is_recording),
                    Err(error) => {
                        Usage::empty(format!("Couldn't read the log: {error:#}"), is_recording)
                    }
                });
            },
        );
        Rc::new_cyclic(|this: &std::rc::Weak<Self>| {
            let this = this.clone();
            let row = Row::choice("period", "Period", None, move |days| {
                SHOWN.set(days.parse().expect("one of the periods"));
                if let Some(this) = this.upgrade() {
                    this.read();
                }
            });
            Self {
                row,
                paths: paths.clone(),
                reader,
            }
        })
    }

    pub fn read(&self) {
        let options = PERIODS.map(|(days, text)| (days.to_string(), text.to_owned()));
        self.row
            .set_options(options.to_vec(), &SHOWN.get().to_string());
        self.reader.start((self.paths.clone(), SHOWN.get()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::totals;

    #[test]
    fn figures() {
        let program = |samples, cpu, wh| totals::Program {
            samples,
            cpu,
            wh,
            ..Default::default()
        };
        // Ten samples in 5 hours at 10 W, so 50 Wh in total.
        let usage = Usage::new(
            Totals {
                samples: 10,
                hours: 5.0,
                average_watts: 10.0,
                programs: [
                    ("big".to_owned(), program(10, 500.0, 25.0)),
                    ("small".to_owned(), program(2, 20.0, 5.0)),
                ]
                .into(),
            },
            false,
        );
        assert_eq!(usage.summary, "5.0 h on battery, 10.0 W on average");
        let program = |name: &str, wh, share, cpu, hours| Program {
            name: name.into(),
            wh,
            share,
            cpu,
            hours,
        };
        assert_eq!(
            usage.programs,
            [
                program("big", 25.0, 0.5, 50.0, 5.0),
                program("small", 5.0, 0.1, 10.0, 1.0)
            ]
        );
        for (on, summary) in [(true, "Not used on battery"), (false, "Recording is off")] {
            assert_eq!(Usage::new(Totals::default(), on).summary, summary);
        }
    }
}
