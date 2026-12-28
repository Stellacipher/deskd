//! What a menu provides, and what it gets to work with.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use gtk4::prelude::*;
use serde::de::DeserializeOwned;

use crate::Host;
use crate::edge::Along;
use crate::rows::{Row, text_label};

/// A menu. It is built once and then shown and hidden.
pub trait Menu: 'static {
    /// Names the menu in commands, and its TOML file.
    const NAME: &'static str;
    const ALONG: Along;
    /// The card's width with 15px text.
    const WIDTH: i32;
    type Config: DeserializeOwned + Clone + Default + PartialEq + 'static;

    fn new(context: &Context, config: Self::Config) -> Rc<Self>;
    /// Fill the card. Called once.
    fn build(self: &Rc<Self>, card: &Card);
    /// The rows that can be selected now, top to bottom. Never empty.
    fn rows(&self) -> Vec<Row>;
    /// Called right before the menu shows.
    fn opened(&self) {}
    fn closed(&self) {}
    /// The TOML file changed, which includes changes the menu made itself.
    fn config_changed(&self, _config: Self::Config) {}
}

type Notify = Rc<dyn Fn(&str, &str)>;

/// What menus get from the program around them.
#[derive(Clone)]
pub struct Context {
    pub paths: Paths,
    pub hypr: Option<Hypr>,
    notify: Notify,
    home: Rc<dyn Fn()>,
}

impl Context {
    /// `notify` shows a title and a text, and `home` opens what Back leads to.
    pub fn new(
        paths: Paths,
        hypr: Option<Hypr>,
        notify: impl Fn(&str, &str) + 'static,
        home: impl Fn() + 'static,
    ) -> Self {
        Self {
            paths,
            hypr,
            notify: Rc::new(notify),
            home: Rc::new(home),
        }
    }

    pub fn notify(&self, title: &str, text: &str) {
        (self.notify)(title, text);
    }

    pub(crate) fn go_home(&self) {
        (self.home)();
    }
}

/// The visible part of a menu, or a section of it.
#[derive(Clone)]
pub struct Card {
    content: gtk4::Box,
    host: Weak<Host>,
    status: Rc<RefCell<Option<Status>>>,
}

impl Card {
    pub(crate) fn new(content: gtk4::Box, host: Weak<Host>) -> Self {
        Self {
            content,
            host,
            status: Rc::default(),
        }
    }

    pub fn title(&self, text: &str) {
        let label = gtk4::Label::builder().label(text).xalign(0.0).build();
        label.add_css_class("mn-title");
        self.content.append(&label);
    }

    pub fn add(&self, row: &Row) {
        row.connect_click(self.host.clone());
        self.content.append(row.widget());
    }

    /// Add a part that can be hidden as a whole.
    pub fn section(&self) -> Self {
        let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        content.add_css_class("mn-section");
        self.content.append(&content);
        Self {
            content,
            ..self.clone()
        }
    }

    pub fn set_visible(&self, on: bool) {
        self.content.set_visible(on);
    }

    /// Add the line that says what went wrong. A menu has at most one.
    pub fn status(&self) -> Status {
        let label = text_label("");
        label.add_css_class("mn-status");
        self.content.append(&label);
        let status = Status(label);
        self.status.replace(Some(status.clone()));
        status
    }

    pub(crate) fn set_status(&self, text: &str) {
        if let Some(status) = &*self.status.borrow() {
            status.set(text);
        }
    }
}

#[derive(Clone)]
pub struct Status(gtk4::Label);

impl Status {
    pub fn set(&self, text: &str) {
        self.0.set_text(text);
    }

    pub fn text(&self) -> String {
        self.0.text().into()
    }
}
