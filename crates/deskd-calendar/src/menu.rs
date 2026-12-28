//! The calendar: a month at a time.

use std::cell::Cell;
use std::rc::Rc;

use deskd_core::field::Marker;
use deskd_ui::edge::Along;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Align, Button, CenterBox, Grid, Label};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;
use jiff::civil::{Date, Weekday};
use jiff::{ToSpan, ZonedDateTime};

const NAMES: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

pub struct CalendarMenu {
    context: Context,
    /// The first day of the month shown.
    month: Cell<Date>,
    title: Label,
    days: Grid,
    date: Label,
}

impl Menu for CalendarMenu {
    const NAME: &'static str = "calendar";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 960;
    const PART: Option<f64> = Some(0.75);
    const CSS: &'static str = include_str!("style.css");
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Marker::set(&context.paths, "calendar", false); // left behind by a crash
        let days = Grid::builder()
            .row_spacing(6)
            .column_spacing(4)
            .column_homogeneous(true)
            .hexpand(true)
            .build();
        Rc::new(Self {
            context: context.clone(),
            month: Cell::new(today().first_of_month()),
            title: label("", "cal-month"),
            days,
            date: label("", "cal-date"),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let turn = |text: &str, by: i32| {
            let button = Button::with_label(text);
            button.add_css_class("cal-turn");
            button.set_focusable(false);
            let menu = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    menu.turn(by);
                }
            });
            button
        };
        let head = CenterBox::new();
        head.add_css_class("cal-head");
        head.set_start_widget(Some(&turn("‹", -1)));
        head.set_center_widget(Some(&self.title));
        head.set_end_widget(Some(&turn("›", 1)));
        self.date.set_halign(Align::Start);
        card.append(&head);
        card.append(&self.days);
        card.append(&self.date);
    }

    fn rows(&self) -> Vec<Row> {
        vec![]
    }

    fn opened(&self) {
        Marker::set(&self.context.paths, "calendar", true);
        self.month.set(today().first_of_month());
        self.show();
    }

    fn closed(&self) {
        Marker::set(&self.context.paths, "calendar", false);
    }

    fn wheel(&self, by: i32) {
        self.turn(by);
    }
}

impl CalendarMenu {
    fn turn(&self, months: i32) {
        self.month
            .set(self.month.get().saturating_add(months.months()));
        self.show();
    }

    fn show(&self) {
        while let Some(child) = self.days.first_child() {
            self.days.remove(&child);
        }
        let (month, today) = (self.month.get(), today());
        self.title.set_text(&month.strftime("%B %Y").to_string());
        self.date
            .set_text(&today.strftime("%A, %d %B %Y").to_string());
        for (column, name) in (1..).zip(NAMES) {
            let label = label(name, "cal-name");
            label.set_hexpand(true);
            self.days.attach(&label, column, 0, 1, 1);
        }
        for (row, week) in (1..).zip(weeks(month)) {
            let number = label(&week_number(&week).to_string(), "cal-week");
            self.days.attach(&number, 0, row, 1, 1);
            for (column, day) in (1..).zip(week) {
                let label = label(&day.day().to_string(), "cal-day");
                label.set_hexpand(true);
                label.set_halign(Align::Center);
                label.set_valign(Align::Center);
                if day.month() != month.month() {
                    label.add_css_class("dim");
                }
                if day == today {
                    label.add_css_class("today");
                }
                self.days.attach(&label, column, row, 1, 1);
            }
        }
    }
}

fn today() -> Date {
    ZonedDateTime::now().date()
}

fn label(text: &str, class: &str) -> Label {
    let label = Label::new(Some(text));
    label.add_css_class(class);
    label
}

type Week = [Date; 7];

/// The weeks with a day of this month in them, from Sunday to Saturday.
fn weeks(month: Date) -> Vec<Week> {
    let before = i64::from(month.weekday().to_sunday_zero_offset());
    let mut day = month.saturating_sub(before.days());
    let mut weeks = Vec::new();
    while day <= month.last_of_month() {
        weeks.push([0, 1, 2, 3, 4, 5, 6].map(|n: i64| day.saturating_add(n.days())));
        day = day.saturating_add(7.days());
    }
    weeks
}

/// The ISO week, which is the one that Thursday is in.
fn week_number(week: &Week) -> i8 {
    let thursday = week.iter().find(|day| day.weekday() == Weekday::Thursday);
    thursday.map_or(0, |day| day.iso_week_date().week())
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn months_have_whole_weeks() {
        let shown = weeks(date(2026, 12, 1));
        assert_eq!(shown.len(), 5);
        assert_eq!(shown[0][0], date(2026, 11, 29));
        assert_eq!(shown[4][6], date(2027, 1, 2));
        // Starts on a Sunday and has exactly four weeks.
        assert_eq!(weeks(date(2026, 2, 1)).len(), 4);
        assert_eq!(weeks(date(2026, 8, 1)).len(), 6);
    }

    #[test]
    fn weeks_are_numbered_by_their_thursday() {
        let numbers = |month| -> Vec<i8> { weeks(month).iter().map(week_number).collect() };
        assert_eq!(numbers(date(2026, 12, 1)), [49, 50, 51, 52, 53]);
        assert_eq!(numbers(date(2027, 1, 1)), [53, 1, 2, 3, 4, 5]);
    }
}
