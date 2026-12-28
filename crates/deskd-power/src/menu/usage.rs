//! Every program in the battery log, opened from the power menu.

use std::cell::OnceCell;
use std::rc::{Rc, Weak};

use deskd_ui::edge::Along;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Box, Label, Orientation};
use deskd_ui::jobs::Newest;
use deskd_ui::list::{Height, List};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::{Row, Uses, info_label, text_label};

use super::period::{Period, Program, Usage};
use crate::log::set_recording;

const LIST_HEIGHT: f64 = 480.0;
/// The columns after the name, and their widths in characters.
const COLUMNS: [(&str, i32); 4] = [("Energy", 9), ("Share", 6), ("CPU", 7), ("Active", 8)];

pub struct UsageMenu {
    context: Context,
    period: Rc<Period>,
    summary: Label,
    programs: OnceCell<List>,
    record: Row,
    /// One change at a time, however fast someone switches.
    recorder: Rc<Newest<bool, Result<(), String>>>,
    back: Row,
}

impl Menu for UsageMenu {
    const NAME: &'static str = "usage";
    const ALONG: Along = Along::End;
    const WIDTH: i32 = 600;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let (menu, switch, switched) = (this.clone(), this.clone(), this.clone());
            Self {
                context: context.clone(),
                period: Period::new(&context.paths, move |usage| {
                    if let Some(menu) = menu.upgrade() {
                        menu.show(usage);
                    }
                }),
                summary: text_label(""),
                programs: OnceCell::new(),
                record: Row::toggle("record", "Record battery usage", move |on| {
                    if let Some(menu) = switch.upgrade() {
                        menu.recorder.start(on);
                    }
                }),
                recorder: Newest::new(
                    |on| set_recording(on).map_err(|error| format!("{error:#}")),
                    move |result| {
                        if let Some(menu) = switched.upgrade() {
                            menu.recorded(result);
                        }
                    },
                ),
                back: Row::back(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.title("Battery usage");
        card.add(&self.period.row);
        self.summary.add_css_class("mn-info");
        card.append(&self.summary);
        let header = Box::new(Orientation::Horizontal, 10);
        header.add_css_class("pw-header");
        let program = text_label("Program");
        program.add_css_class("mn-info");
        header.append(&program);
        add_columns(&header, COLUMNS.map(|(heading, _)| heading.to_owned()));
        card.append(&header);
        let _ = self.programs.set(card.list(Height::Fixed(LIST_HEIGHT)));
        card.note("Estimated from CPU use, without screen, graphics or network")
            .add_css_class("mn-status");
        card.add(&self.record);
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![self.period.row.clone()];
        rows.extend(self.programs.get().into_iter().flat_map(|list| list.rows()));
        rows.extend([self.record.clone(), self.back.clone()]);
        rows.retain(Row::is_enabled);
        rows
    }

    fn opened(&self) {
        self.record.set_enabled(false); // until its state is known
        self.period.read();
    }
}

impl UsageMenu {
    /// Show what came of switching the log on or off.
    fn recorded(&self, result: Result<(), String>) {
        if let Err(problem) = result {
            let title = "Couldn't switch the recording of battery usage";
            self.context.notify(title, &problem);
        }
        self.period.read();
    }

    fn show(&self, usage: Usage) {
        self.record.set_on(usage.is_recording);
        self.record.set_enabled(true);
        self.summary.set_text(&usage.summary);
        let Some(list) = self.programs.get() else {
            return;
        };
        let rows = usage.programs.iter().map(|program| self.row(program));
        list.set_rows(rows.collect());
        list.to_top();
        if self.context.is_open(Self::NAME) {
            self.context.rows_changed();
        }
    }

    /// Only shows figures. Selecting it scrolls the list from the keyboard.
    fn row(&self, program: &Program) -> Row {
        let widget = Box::new(Orientation::Horizontal, 10);
        widget.append(&text_label(&program.name));
        add_columns(
            &widget,
            [
                format!("{:.1} Wh", program.wh),
                if program.share >= 0.01 {
                    format!("{:.0}%", program.share * 100.0)
                } else {
                    "<1%".into()
                },
                format!("{:.0}%", program.cpu),
                duration(program.hours),
            ],
        );
        let key = format!("program-{}", program.name);
        Row::custom(&key, None, widget, Uses::default())
    }
}

fn add_columns(line: &Box, texts: [String; 4]) {
    for ((_, width), text) in COLUMNS.iter().zip(texts) {
        let cell = info_label(&text);
        cell.set_xalign(1.0);
        cell.set_width_chars(*width);
        line.append(&cell);
    }
}

fn duration(hours: f64) -> String {
    let minutes = (hours * 60.0).round().max(1.0) as u64;
    if minutes >= 60 {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

#[cfg(test)]
mod tests {
    use super::duration;

    #[test]
    fn durations() {
        for (hours, text) in [
            (0.001, "1m"),
            (0.99, "59m"),
            (0.999, "1h 00m"),
            (2.5, "2h 30m"),
        ] {
            assert_eq!(duration(hours), text);
        }
    }
}
