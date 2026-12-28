//! The rows that menus are made of.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;

use crate::Host;

/// A row that can be selected. Copies are the same row.
#[derive(Clone)]
pub struct Row(Rc<Inner>);

struct Inner {
    key: String,
    letter: Option<char>,
    widget: gtk4::Box,
    kind: Kind,
}

enum Kind {
    Action {
        label: gtk4::Label,
        hint: gtk4::Label,
        text: String,
        confirm: Option<String>,
        armed: Cell<bool>,
        run: Box<dyn Fn()>,
    },
    Toggle {
        switch: gtk4::Switch,
        changed: Box<dyn Fn(bool)>,
    },
    Number(Number),
    Back,
}

struct Number {
    spec: NumberSpec,
    value: Cell<f64>,
    shown: gtk4::Label,
    entry: gtk4::Entry,
    arrows: gtk4::Label,
    changed: Box<dyn Fn(f64)>,
}

/// The numbers a row takes.
pub struct NumberSpec {
    pub lowest: f64,
    pub highest: f64,
    /// The next value up (1) or down (-1).
    pub step: fn(f64, i32) -> f64,
    /// Reads a typed number, or None if it isn't allowed.
    pub parse: fn(&str) -> Option<f64>,
}

/// What a row wants done after it was used.
pub(crate) enum Used {
    Done,
    /// Something to tell in the status line.
    Say(String),
    GoBack,
}

/// A label that is shortened instead of widening the card.
pub(crate) fn text_label(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .max_width_chars(1)
        .ellipsize(EllipsizeMode::End)
        .build()
}

fn info_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.add_css_class("mn-info");
    label
}

fn set_class(widget: &gtk4::Box, name: &str, on: bool) {
    if on {
        widget.add_css_class(name)
    } else {
        widget.remove_css_class(name)
    }
}

fn show_number(value: f64) -> String {
    format!("{value:?}") // 1.0, not 1
}

impl Row {
    fn new(key: &str, letter: Option<char>, widget: gtk4::Box, kind: Kind) -> Self {
        widget.add_css_class("mn-row");
        Self(Rc::new(Inner {
            key: key.to_owned(),
            letter,
            widget,
            kind,
        }))
    }

    /// Runs something. With `confirm`, only after Y or using it twice. The letter
    /// uses the row from anywhere in the menu.
    pub fn action(
        key: &str,
        text: &str,
        letter: Option<char>,
        confirm: Option<&str>,
        run: impl Fn() + 'static,
    ) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let (label, hint) = (text_label(text), info_label(&letter_hint(letter)));
        widget.append(&label);
        widget.append(&hint);
        let kind = Kind::Action {
            label,
            hint,
            text: text.to_owned(),
            confirm: confirm.map(str::to_owned),
            armed: Cell::new(false),
            run: Box::new(run),
        };
        Self::new(key, letter, widget, kind)
    }

    pub fn toggle(key: &str, text: &str, changed: impl Fn(bool) + 'static) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        // The whole row takes the click, so the switch itself doesn't.
        let switch = gtk4::Switch::builder()
            .can_target(false)
            .focusable(false)
            .valign(gtk4::Align::Center)
            .build();
        widget.append(&text_label(text));
        widget.append(&switch);
        Self::new(
            key,
            None,
            widget,
            Kind::Toggle {
                switch,
                changed: Box::new(changed),
            },
        )
    }

    /// Left and Right change the number, and Enter lets you type one.
    pub fn number(
        key: &str,
        text: &str,
        spec: NumberSpec,
        changed: impl Fn(f64) + 'static,
    ) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let shown = gtk4::Label::builder().xalign(1.0).build();
        let entry = gtk4::Entry::builder()
            .width_chars(5)
            .max_width_chars(5)
            .visible(false)
            .build();
        let arrows = info_label("‹ ›");
        widget.append(&text_label(text));
        widget.append(&shown);
        widget.append(&entry);
        widget.append(&arrows);
        let value = Cell::new(spec.lowest);
        let changed = Box::new(changed);
        let number = Number {
            spec,
            value,
            shown,
            entry,
            arrows,
            changed,
        };
        Self::new(key, None, widget, Kind::Number(number))
    }

    /// Returns to where the menu was opened from.
    pub fn back() -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        widget.append(&gtk4::Label::builder().label("← Back").hexpand(true).build());
        widget.add_css_class("mn-back");
        Self::new("back", None, widget, Kind::Back)
    }

    pub fn key(&self) -> &str {
        &self.0.key
    }

    /// Show whether a toggle is on.
    pub fn set_on(&self, on: bool) {
        if let Kind::Toggle { switch, .. } = &self.0.kind {
            switch.set_active(on);
        }
    }

    pub fn set_number(&self, value: f64) {
        if let Kind::Number(number) = &self.0.kind {
            number.value.set(value);
            number.shown.set_text(&show_number(value));
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.0.widget.set_sensitive(on);
    }

    pub fn is_enabled(&self) -> bool {
        self.0.widget.get_sensitive()
    }

    pub fn is_selected(&self) -> bool {
        self.0.widget.has_css_class("selected")
    }

    pub(crate) fn widget(&self) -> &gtk4::Box {
        &self.0.widget
    }

    pub(crate) fn letter(&self) -> Option<char> {
        self.0.letter
    }

    pub(crate) fn set_selected(&self, on: bool) {
        set_class(&self.0.widget, "selected", on);
    }

    pub(crate) fn connect_click(&self, host: Weak<Host>) {
        let click = gtk4::GestureClick::new();
        // The widget owns the gesture, so a strong row here would never be freed.
        let row = Rc::downgrade(&self.0);
        click.connect_released(move |_, presses, _, _| {
            if let (Some(host), Some(row)) = (host.upgrade(), row.upgrade()) {
                host.click(&Self(row), presses);
            }
        });
        self.0.widget.add_controller(click);
    }

    pub(crate) fn is_armed(&self) -> bool {
        matches!(&self.0.kind, Kind::Action { armed, .. } if armed.get())
    }

    pub(crate) fn is_typing(&self) -> bool {
        matches!(&self.0.kind, Kind::Number(number) if number.entry.get_visible())
    }

    /// Take back a first press or typing that wasn't finished.
    pub(crate) fn reset(&self) {
        if self.is_armed() {
            self.arm(false);
        }
        if let Kind::Number(number) = &self.0.kind
            && self.is_typing()
        {
            number.type_in(false);
        }
    }

    fn arm(&self, on: bool) {
        let Kind::Action {
            label,
            hint,
            text,
            confirm,
            armed,
            ..
        } = &self.0.kind
        else {
            return;
        };
        armed.set(on);
        label.set_text(confirm.as_ref().filter(|_| on).unwrap_or(text));
        hint.set_text(&if on {
            "Y / N".to_owned()
        } else {
            letter_hint(self.0.letter)
        });
        set_class(&self.0.widget, "danger", on);
    }

    pub(crate) fn adjust(&self, by: i32) {
        if let Kind::Number(number) = &self.0.kind {
            self.set_number((number.spec.step)(number.value.get(), by));
            (number.changed)(number.value.get());
        }
    }

    pub(crate) fn activate(&self) -> Used {
        match &self.0.kind {
            Kind::Action { confirm, run, .. } => {
                if confirm.is_some() && !self.is_armed() {
                    self.arm(true);
                } else {
                    self.arm(false);
                    run();
                }
            }
            Kind::Toggle { switch, changed } => {
                switch.set_active(!switch.is_active());
                changed(switch.is_active());
            }
            Kind::Number(number) if !self.is_typing() => {
                number.entry.set_text(&show_number(number.value.get()));
                number.type_in(true);
            }
            Kind::Number(number) => {
                let Some(value) = (number.spec.parse)(&number.entry.text()) else {
                    let NumberSpec {
                        lowest, highest, ..
                    } = number.spec;
                    return Used::Say(format!("Enter a number from {lowest} to {highest}"));
                };
                number.type_in(false);
                self.set_number(value);
                (number.changed)(value);
                return Used::Say(String::new());
            }
            Kind::Back => return Used::GoBack,
        }
        Used::Done
    }
}

fn letter_hint(letter: Option<char>) -> String {
    letter
        .map(|letter| letter.to_uppercase().to_string())
        .unwrap_or_default()
}

impl Number {
    fn type_in(&self, on: bool) {
        if !on && let Some(root) = self.entry.root() {
            root.set_focus(None::<&gtk4::Widget>);
        }
        self.entry.set_visible(on);
        self.shown.set_visible(!on);
        self.arrows.set_visible(!on);
        if on {
            self.entry.grab_focus(); // also selects the text, so typing replaces it
        }
    }
}
