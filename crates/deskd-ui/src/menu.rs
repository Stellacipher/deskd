//! What a menu provides, and what it gets to work with.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_core::settings::{Apps, Settings};
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;
use serde::de::DeserializeOwned;

use crate::Host;
use crate::edge::Along;
use crate::list::{Group, Height, List};
use crate::look::Look;
use crate::rows::{Row, set_class, text_label};

/// A menu. It is built once and then shown and hidden.
pub trait Menu: 'static {
    /// Names the menu in commands, and its TOML file.
    const NAME: &'static str;
    const ALONG: Along;
    /// The card's width with 15px text.
    const WIDTH: i32;
    /// A part of the screen's width instead.
    const PART: Option<f64> = None;
    /// Styles for its own contents, for 15px text.
    const CSS: &'static str = "";
    type Config: DeserializeOwned + Clone + Default + PartialEq + 'static;

    fn new(context: &Context, config: Self::Config) -> Rc<Self>;
    /// Fill the card. Called once.
    fn build(self: &Rc<Self>, card: &Card);
    /// The rows that can be selected now, top to bottom.
    fn rows(&self) -> Vec<Row>;
    /// Called right before the menu shows.
    fn opened(&self) {}
    fn closed(&self) {}
    /// The TOML file changed, which includes changes the menu made itself.
    fn config_changed(&self, _config: Self::Config) {}
    /// The key of the row to select first, if it isn't the top one.
    fn first(&self) -> Option<String> {
        None
    }
    /// The search changed; see `Card::search`.
    fn searched(&self, _text: &str) {}
    /// The key of the row to select after a search, if it isn't the top one.
    fn found(&self) -> Option<String> {
        None
    }
    /// Whether typing searches now.
    fn can_search(&self) -> bool {
        true
    }
    /// Get a key press as it is, such as to assign it to something. Returns whether
    /// that is all to do with it.
    fn captured(&self, _press: &Press) -> bool {
        false
    }
    /// Use a key before the menu does. Returns whether it did.
    fn key(&self, _row: Option<&Row>, _key: Key) -> bool {
        false
    }
    /// The key of the row that an arrow key leads to, if not the next one.
    fn beside(&self, _row: &Row, _arrow: Arrow) -> Option<String> {
        None
    }
    /// The user moved to a row, with the arrow keys or a click.
    fn moved_to(&self, _row: &Row) {}
    /// The menu was opened for something that may not be a row. Returns whether it was.
    fn opened_for(&self, _what: &str) -> bool {
        false
    }
    /// The mouse wheel turned down (1) or up (-1) anywhere on the screen.
    fn wheel(&self, _by: i32) {}
    /// Size what isn't sized by styles. Called with each new look, and before the menu
    /// slides open.
    fn fit(&self, _look: &Look) {}
}

/// A key with the modifiers that were held.
pub struct Press {
    pub key: Key,
    /// The place on the keyboard, whatever the modifiers and the layout make of it.
    pub code: u32,
    pub held: ModifierType,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrow {
    Up,
    Down,
    Left,
    Right,
}

/// For menus without a TOML file of their own.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoSettings {}

type Notify = Rc<dyn Fn(&str, &str)>;
/// The menu that Back leads to if none led here.
pub const HOME: &str = "control";

/// What menus get from the program around them.
#[derive(Clone)]
pub struct Context {
    pub paths: Paths,
    pub hypr: Option<Hypr>,
    notify: Notify,
    host: Rc<RefCell<Weak<Host>>>,
}

impl Context {
    /// `notify` shows a title and a text.
    pub fn new(paths: Paths, hypr: Option<Hypr>, notify: impl Fn(&str, &str) + 'static) -> Self {
        Self {
            paths,
            hypr,
            notify: Rc::new(notify),
            host: Rc::default(),
        }
    }

    pub fn notify(&self, title: &str, text: &str) {
        (self.notify)(title, text);
    }

    pub(crate) fn set_host(&self, host: &Rc<Host>) {
        self.host.replace(Rc::downgrade(host));
    }

    fn host(&self) -> Option<Rc<Host>> {
        self.host.borrow().upgrade()
    }

    /// Open another menu in place of the open one, which its Back leads to.
    pub fn go_to(&self, menu: &str) {
        if let Some(host) = self.host() {
            host.go_to(menu);
        }
    }

    /// Close whatever is open.
    pub fn close(&self) {
        if let Some(host) = self.host() {
            host.close();
        }
    }

    /// Close, and start a program that goes on without deskd.
    pub fn leave_for(&self, words: &[impl AsRef<str>]) {
        self.close();
        let words: Vec<&str> = words.iter().map(AsRef::as_ref).collect();
        let started = match &self.hypr {
            Some(hypr) => hypr.exec(&words).map_err(|error| error.to_string()),
            None => Err("Hyprland isn't running".to_owned()),
        };
        if let Err(problem) = started {
            self.notify(&format!("{} didn't start", words[0]), &problem);
        }
    }

    /// Close and run a command in the user's terminal.
    pub fn leave_for_terminal(&self, command: &[&str]) {
        self.leave_for(&self.apps().terminal(command));
    }

    /// The programs to open. A mistake in config.toml was reported when it was read.
    pub fn apps(&self) -> Apps {
        Settings::load(&self.paths).unwrap_or_default().apps
    }

    /// Read the settings files again now, after changing one.
    pub fn reload(&self) {
        if let Some(host) = self.host() {
            host.reload_all();
        }
    }

    /// Select a row of the open menu and scroll to it.
    pub fn select(&self, key: &str) {
        if let Some(host) = self.host() {
            host.select_key(key);
        }
    }

    pub(crate) fn mark(&self, key: &str) {
        if let Some(host) = self.host() {
            host.mark(key);
        }
    }

    /// Select the same row again, as the rows changed.
    pub fn rows_changed(&self) {
        if let Some(host) = self.host() {
            host.rows_changed();
        }
    }

    /// Type into the selected row, if it takes text, or else stop typing.
    pub fn focus_selected(&self) {
        if let Some(host) = self.host() {
            host.focus_selected();
        }
    }

    /// Hide the open menu for a moment, so that Hyprland gives it a place again.
    pub fn show_again(&self) {
        if let Some(host) = self.host() {
            host.show_again();
        }
    }

    /// Use changed theme colors.
    pub fn refresh_style(&self) {
        if let Some(host) = self.host() {
            host.refresh_style();
        }
    }

    /// Size the open menu's lists again.
    pub fn fit(&self) {
        if let Some(host) = self.host() {
            host.fit();
        }
    }

    /// For a menu's `key`: whether this is only the repeat of a held key.
    pub fn is_repeat(&self, key: Key) -> bool {
        self.host().is_some_and(|host| host.hold(key.to_lower()))
    }

    pub fn is_open(&self, menu: &str) -> bool {
        self.host().is_some_and(|host| host.current() == Some(menu))
    }

    pub fn look(&self) -> Look {
        self.host().map(|host| host.look()).unwrap_or_default()
    }
}

/// The visible part of a menu, or a section of it.
#[derive(Clone)]
pub struct Card {
    content: gtk4::Box,
    host: Weak<Host>,
    shared: Rc<Shared>,
}

/// What a card has once, with all its sections.
#[derive(Default)]
struct Shared {
    status: RefCell<Option<Status>>,
    search: RefCell<Option<Search>>,
    lists: RefCell<Vec<List>>,
}

/// What was typed, and the line that shows it.
struct Search {
    label: gtk4::Label,
    text: String,
}

impl Card {
    pub(crate) fn new(content: gtk4::Box, host: Weak<Host>) -> Self {
        Self {
            content,
            host,
            shared: Rc::default(),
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

    pub fn add_css_class(&self, name: &str) {
        self.content.add_css_class(name);
    }

    pub fn set_enabled(&self, on: bool) {
        self.content.set_sensitive(on);
    }

    /// Add the line that says what went wrong. A menu has at most one.
    pub fn status(&self) -> Status {
        let label = text_label("");
        label.add_css_class("mn-status");
        self.content.append(&label);
        let status = Status(label);
        self.shared.status.replace(Some(status.clone()));
        status
    }

    /// Add anything else.
    pub fn append(&self, widget: &impl IsA<gtk4::Widget>) {
        self.content.append(widget);
    }

    /// Remove everything, to fill it again.
    pub fn clear(&self) {
        while let Some(child) = self.content.first_child() {
            self.content.remove(&child);
        }
    }

    /// Add a small line of text.
    pub fn note(&self, text: &str) -> gtk4::Label {
        let label = text_label(text);
        label.add_css_class("mn-info");
        self.content.append(&label);
        label
    }

    /// Add the line that shows the search. Typing then searches, and the menu's
    /// `searched` gets the text.
    pub fn search(&self) {
        let label = text_label("");
        label.add_css_class("mn-search");
        self.content.append(&label);
        let text = String::new();
        self.shared.search.replace(Some(Search { label, text }));
        self.set_search("");
    }

    /// What is searched for, if typing searches.
    pub(crate) fn searching(&self) -> Option<String> {
        let search = self.shared.search.borrow();
        search.as_ref().map(|search| search.text.clone())
    }

    pub(crate) fn set_search(&self, text: &str) {
        if let Some(search) = &mut *self.shared.search.borrow_mut() {
            text.clone_into(&mut search.text);
            search.label.set_text(&if text.is_empty() {
                "Type to search".to_owned()
            } else {
                format!("Search: {text}")
            });
            set_class(&search.label, "active", !text.is_empty());
        }
    }

    /// Add a place for rows that come and go.
    pub fn group(&self) -> Group {
        let group = Group::new(self.host.clone());
        self.content.append(group.content());
        group
    }

    pub fn list(&self, height: Height) -> List {
        let list = List::new(self.host.clone(), height);
        self.content.append(list.widget());
        self.shared.lists.borrow_mut().push(list.clone());
        list
    }

    pub(crate) fn fit(&self, look: &Look, space: i32) {
        let lists = self.shared.lists.borrow();
        for list in &*lists {
            list.fit(look, space);
        }
        // What is around the lists can need more than the rest of the screen.
        let (_, height, ..) = self.content.measure(gtk4::Orientation::Vertical, -1);
        if height > space
            && let Some(last) = lists.last()
        {
            last.shrink(height - space);
        }
    }

    pub(crate) fn set_status(&self, text: &str) {
        if let Some(status) = &*self.shared.status.borrow() {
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
