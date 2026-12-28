//! The rows that menus are made of.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use deskd_core::text::has_words;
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
        text: RefCell<String>,
        confirm: Option<String>,
        armed: Cell<bool>,
        run: Box<dyn Fn()>,
    },
    Toggle {
        switch: gtk4::Switch,
        words: String,
        changed: Box<dyn Fn(bool)>,
    },
    Number(Number),
    Mark {
        mark: gtk4::Label,
        info: gtk4::Label,
        words: String,
        run: Box<dyn Fn()>,
    },
    Choice {
        shown: gtk4::Label,
        arrows: gtk4::Label,
        options: RefCell<Vec<(String, String)>>,
        value: RefCell<String>,
        changed: Box<dyn Fn(&str)>,
    },
    Entry {
        entry: gtk4::Editable,
        submit: Box<dyn Fn(&str)>,
    },
    Custom(Uses),
    Back,
}

impl PartialEq for Row {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// What a row that a menu built itself does.
#[derive(Default)]
pub struct Uses {
    /// Enter, or a click.
    pub activate: Option<Box<dyn Fn()>>,
    /// Left (-1) and Right (1).
    pub adjust: Option<Box<dyn Fn(i32)>>,
    /// A click only selects it, as it has buttons of its own.
    pub has_buttons: bool,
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
    pub show: fn(f64) -> String,
}

/// What a row wants done after it was used.
pub(crate) enum Used {
    Done,
    /// Something to tell in the status line.
    Say(String),
    GoBack,
}

/// A label that is shortened instead of widening the card.
pub fn text_label(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .max_width_chars(1)
        .ellipsize(EllipsizeMode::End)
        .build()
}

pub fn mark_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::builder().label(text).width_chars(2).build();
    label.add_css_class("mn-mark");
    label
}

pub fn info_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.add_css_class("mn-info");
    label
}

pub fn set_class(widget: &impl IsA<gtk4::Widget>, name: &str, on: bool) {
    if on {
        widget.add_css_class(name)
    } else {
        widget.remove_css_class(name)
    }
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
            text: RefCell::new(text.to_owned()),
            confirm: confirm.map(str::to_owned),
            armed: Cell::new(false),
            run: Box::new(run),
        };
        Self::new(key, letter, widget, kind)
    }

    pub fn toggle(key: &str, text: &str, changed: impl Fn(bool) + 'static) -> Self {
        Self::toggle_with_mark(key, text, None, changed)
    }

    /// A toggle that starts with an icon.
    pub fn toggle_with_mark(
        key: &str,
        text: &str,
        mark: Option<&str>,
        changed: impl Fn(bool) + 'static,
    ) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        if let Some(mark) = mark {
            widget.append(&mark_label(mark));
        }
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
                words: text.to_owned(),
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

    /// Starts with an icon or a check mark. `words` find it too, besides the text.
    pub fn mark(
        key: &str,
        text: &str,
        mark: &str,
        words: &str,
        letter: Option<char>,
        run: impl Fn() + 'static,
    ) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let mark = mark_label(mark);
        let info = info_label(&letter_hint(letter));
        widget.append(&mark);
        widget.append(&text_label(text));
        widget.append(&info);
        let kind = Kind::Mark {
            mark,
            info,
            words: format!("{text} {words}"),
            run: Box::new(run),
        };
        Self::new(key, letter, widget, kind)
    }

    /// Shows a value. Left and Right, or Enter, pick another. `changed` gets it.
    pub fn choice(
        key: &str,
        text: &str,
        letter: Option<char>,
        changed: impl Fn(&str) + 'static,
    ) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let shown = gtk4::Label::builder().xalign(1.0).build();
        let arrows = info_label("‹ ›");
        widget.append(&text_label(text));
        widget.append(&shown);
        widget.append(&arrows);
        let kind = Kind::Choice {
            shown,
            arrows,
            options: RefCell::default(),
            value: RefCell::default(),
            changed: Box::new(changed),
        };
        Self::new(key, letter, widget, kind)
    }

    /// Takes a text, which `submit` gets on Enter. A secret one isn't shown.
    pub fn entry(
        key: &str,
        hint: &str,
        text: &str,
        secret: bool,
        submit: impl Fn(&str) + 'static,
    ) -> Self {
        let widget = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        let entry: gtk4::Editable = if secret {
            let entry = gtk4::PasswordEntry::builder()
                .show_peek_icon(true)
                .placeholder_text(hint)
                .build();
            entry.upcast()
        } else {
            let entry = gtk4::Entry::builder().placeholder_text(hint).build();
            entry.upcast()
        };
        entry.set_text(text);
        entry.set_hexpand(true);
        widget.append(&entry);
        let submit = Box::new(submit);
        Self::new(key, None, widget, Kind::Entry { entry, submit })
    }

    /// A row with other contents.
    pub fn custom(key: &str, letter: Option<char>, widget: gtk4::Box, uses: Uses) -> Self {
        Self::new(key, letter, widget, Kind::Custom(uses))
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

    /// What an action says it does.
    pub fn text(&self) -> String {
        match &self.0.kind {
            Kind::Action { text, .. } => text.borrow().clone(),
            _ => String::new(),
        }
    }

    /// Have an action say something else.
    pub fn set_text(&self, new: &str) {
        if let Kind::Action { label, text, .. } = &self.0.kind {
            text.replace(new.to_owned());
            if !self.is_armed() {
                label.set_text(new);
            }
        }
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
            number.shown.set_text(&(number.spec.show)(value));
        }
    }

    pub fn set_mark(&self, text: &str) {
        if let Kind::Mark { mark, .. } = &self.0.kind {
            mark.set_text(text);
        }
    }

    /// Show something at the right end of a row with a mark.
    pub fn set_info(&self, text: &str) {
        if let Kind::Mark { info, .. } = &self.0.kind {
            info.set_text(text);
        }
    }

    /// Show a value, out of options: (value, text).
    pub fn set_options(&self, new: Vec<(String, String)>, to: &str) {
        if let Kind::Choice {
            shown,
            arrows,
            options,
            value,
            ..
        } = &self.0.kind
        {
            let text = new.iter().find(|(value, _)| value == to);
            shown.set_text(text.map_or(to, |(_, text)| text));
            arrows.set_opacity(if new.len() > 1 { 1.0 } else { 0.0 });
            value.replace(to.to_owned());
            options.replace(new);
        }
    }

    /// The value of a choice.
    pub fn value(&self) -> String {
        match &self.0.kind {
            Kind::Choice { value, .. } => value.borrow().clone(),
            _ => String::new(),
        }
    }

    /// The text typed so far.
    pub fn typed(&self) -> String {
        match &self.0.kind {
            Kind::Entry { entry, .. } => entry.text().into(),
            _ => String::new(),
        }
    }

    /// Whether a search finds it.
    pub fn matches(&self, search: &str) -> bool {
        match &self.0.kind {
            Kind::Mark { words, .. } | Kind::Toggle { words, .. } => has_words(words, search),
            _ => true,
        }
    }

    pub fn set_visible(&self, on: bool) {
        self.0.widget.set_visible(on);
    }

    pub fn is_visible(&self) -> bool {
        self.0.widget.get_visible()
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

    pub fn widget(&self) -> &gtk4::Box {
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

    /// Whether it waits for an answer to its question.
    pub fn is_armed(&self) -> bool {
        matches!(&self.0.kind, Kind::Action { armed, .. } if armed.get())
    }

    pub(crate) fn is_typing(&self) -> bool {
        matches!(&self.0.kind, Kind::Number(number) if number.entry.get_visible())
    }

    /// Whether it has an entry that a click may go to.
    pub(crate) fn takes_text(&self) -> bool {
        self.is_typing() || matches!(&self.0.kind, Kind::Entry { .. })
    }

    pub(crate) fn has_buttons(&self) -> bool {
        matches!(&self.0.kind, Kind::Custom(uses) if uses.has_buttons)
    }

    /// Type into it, if it takes text.
    pub(crate) fn focus(&self) {
        if let Kind::Entry { entry, .. } = &self.0.kind {
            entry.grab_focus();
        }
    }

    /// Put the cursor behind the text, which taking the focus selects.
    pub(crate) fn go_on_typing(&self) {
        if let Kind::Entry { entry, .. } = &self.0.kind {
            entry.set_position(-1);
        }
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
        label.set_text(confirm.as_ref().filter(|_| on).unwrap_or(&text.borrow()));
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
        if let Kind::Custom(Uses {
            adjust: Some(adjust),
            ..
        }) = &self.0.kind
        {
            adjust(by);
        }
        self.choose(by);
    }

    /// Go to another option.
    fn choose(&self, by: i32) {
        let Kind::Choice {
            options,
            value,
            changed,
            ..
        } = &self.0.kind
        else {
            return;
        };
        let all = options.borrow().clone();
        let at = all
            .iter()
            .position(|(option, _)| *option == *value.borrow());
        let to = match at {
            _ if all.is_empty() => return,
            Some(_) if all.len() == 1 => return,
            Some(at) => (at as i32 + by).rem_euclid(all.len() as i32) as usize,
            None => 0,
        };
        let to = all[to].0.clone();
        self.set_options(all, &to);
        changed(&to);
    }

    pub(crate) fn activate(&self) -> Used {
        match &self.0.kind {
            Kind::Mark { run, .. } => run(),
            Kind::Choice { .. } => self.choose(1),
            Kind::Entry { entry, submit } => submit(&entry.text()),
            Kind::Custom(uses) => {
                if let Some(activate) = &uses.activate {
                    activate();
                }
            }
            Kind::Action { confirm, run, .. } => {
                if confirm.is_some() && !self.is_armed() {
                    self.arm(true);
                } else {
                    self.arm(false);
                    run();
                }
            }
            Kind::Toggle {
                switch, changed, ..
            } => {
                switch.set_active(!switch.is_active());
                changed(switch.is_active());
            }
            Kind::Number(number) if !self.is_typing() => {
                number
                    .entry
                    .set_text(&(number.spec.show)(number.value.get()));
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
