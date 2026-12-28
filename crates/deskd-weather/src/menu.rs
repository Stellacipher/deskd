//! The forecast. It shows the last download at once, and a new one when it arrives.

use std::cell::{Cell, OnceCell};
use std::rc::{Rc, Weak};

use deskd_core::field::Marker;
use deskd_ui::edge::Along;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Align, Box, Label, Orientation};
use deskd_ui::jobs::background;
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;
use jiff::ZonedDateTime;

use crate::forecast::{self, Day, Forecast};

pub struct WeatherMenu {
    this: Weak<Self>,
    context: Context,
    card: OnceCell<Card>,
    downloading: Cell<bool>,
}

impl Menu for WeatherMenu {
    const NAME: &'static str = "weather";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 540;
    const CSS: &'static str = include_str!("style.css");
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Marker::set(&context.paths, "weather", false); // left behind by a crash
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            context: context.clone(),
            card: OnceCell::new(),
            downloading: Cell::new(false),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let _ = self.card.set(card.clone());
        self.show(forecast::cached(&self.context.paths).as_ref(), "");
    }

    fn rows(&self) -> Vec<Row> {
        vec![]
    }

    fn opened(&self) {
        Marker::set(&self.context.paths, "weather", true);
        let paths = self.context.paths.clone();
        let cached = forecast::cached(&paths);
        self.show(cached.as_ref(), "Loading weather…");
        if self.downloading.get() || (cached.is_some() && forecast::is_new(&paths)) {
            return;
        }
        self.downloading.set(true);
        let menu = self.this.clone();
        background(
            move || forecast::download(&paths),
            move |new| {
                let Some(menu) = menu.upgrade() else { return };
                menu.downloading.set(false);
                match new {
                    Ok(new) => menu.show(Some(&new), ""),
                    Err(error) => {
                        eprintln!("no new forecast: {error:#}");
                        let old = forecast::cached(&menu.context.paths);
                        menu.show(old.as_ref(), "Weather unavailable");
                    }
                }
            },
        );
    }

    fn closed(&self) {
        Marker::set(&self.context.paths, "weather", false);
    }
}

impl WeatherMenu {
    /// Show a forecast, or a text if there is none.
    fn show(&self, forecast: Option<&Forecast>, otherwise: &str) {
        let Some(card) = self.card.get() else { return };
        card.clear();
        let Some(forecast) = forecast else {
            card.append(&label(otherwise, "wx-none"));
            return;
        };
        let now = Box::new(Orientation::Horizontal, 14);
        now.add_css_class("wx-now");
        let place = Box::new(Orientation::Vertical, 0);
        place.set_valign(Align::Center);
        for (text, class) in [(&forecast.place, "wx-place"), (&forecast.sky, "wx-sky")] {
            let label = label(text, class);
            label.set_xalign(0.0);
            label.set_wrap(true);
            place.append(&label);
        }
        now.append(&label(&forecast.temperature, "wx-temperature"));
        now.append(&place);
        card.append(&now);

        let details = columns("wx-details");
        for (name, value) in &forecast.details {
            details.append(&column([(value, "wx-value"), (name, "wx-name")]));
        }
        card.append(&details);

        let days = columns("wx-days");
        for day in &forecast.days {
            days.append(&column([
                (&name(day), "wx-day"),
                (day.icon, "wx-icon"),
                (&day.temperatures, "wx-range"),
            ]));
        }
        card.append(&days);
    }
}

fn name(day: &Day) -> String {
    match day.date {
        Some(date) if date == ZonedDateTime::now().date() => "Today".into(),
        Some(date) => date.strftime("%a").to_string(),
        None => String::new(),
    }
}

fn label(text: &str, class: &str) -> Label {
    let label = Label::new(Some(text));
    label.add_css_class(class);
    label
}

fn columns(class: &str) -> Box {
    let columns = Box::new(Orientation::Horizontal, 0);
    columns.set_homogeneous(true);
    columns.add_css_class(class);
    columns
}

fn column<const N: usize>(texts: [(&str, &str); N]) -> Box {
    let column = Box::new(Orientation::Vertical, 0);
    for (text, class) in texts {
        column.append(&label(text, class));
    }
    column
}
