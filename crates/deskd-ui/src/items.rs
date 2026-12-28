//! A list of things such as networks, where each opens to show what can be done with it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::gdk::Key;
use gtk4::glib;
use gtk4::pango::{EllipsizeMode, WrapMode};
use gtk4::prelude::*;

use crate::list::{Group, Height, List, scroll_to};
use crate::menu::{Card, Context, Status};
use crate::rows::{Row, Uses, info_label, mark_label, set_class, text_label};

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub name: String,
    /// Shown before the name.
    pub mark: String,
    /// Shown at the right end.
    pub info: String,
}

/// Something below an open item.
pub enum Detail {
    Row(Row),
    Text(gtk4::Label),
}

impl From<Row> for Detail {
    fn from(row: Row) -> Self {
        Self::Row(row)
    }
}

impl Detail {
    /// A small line about the item.
    pub fn note(text: &str) -> Self {
        let label = text_label(text);
        label.add_css_class("mn-info");
        label.add_css_class("mn-about");
        Self::Text(label)
    }

    /// On as many lines as it needs.
    pub fn question(text: &str) -> Self {
        let label = text_label(text);
        label.set_ellipsize(EllipsizeMode::None);
        label.set_wrap(true);
        label.set_wrap_mode(WrapMode::WordChar);
        label.add_css_class("mn-question");
        Self::Text(label)
    }
}

/// The menu that a list of items belongs to.
pub trait Owner: 'static {
    /// What shows below an open item.
    fn details(&self, key: &str) -> Vec<Detail>;
    /// An item was used. Returns whether to open it.
    fn opens(&self, _key: &str) -> bool {
        true
    }
    /// A question was left without an answer: by Esc, or by closing its item. After Esc it
    /// stays until the items are closed.
    fn cancelled(&self);
}

/// Items keep their place while the menu is open: new ones come last, and those that
/// went away get dim. So nothing moves under the pointer.
pub struct Items {
    this: Weak<Self>,
    context: Context,
    /// The menu's name, and its title in notifications.
    menu: &'static str,
    title: &'static str,
    owner: Weak<dyn Owner>,
    list: List,
    status: Status,
    back: Row,
    entries: RefCell<Vec<Rc<Entry>>>,
    /// The key of the open item.
    opened: RefCell<Option<String>>,
    /// What its rows offer now, as (key, text). None: not known.
    offers: RefCell<Option<Vec<(String, String)>>>,
    /// Whether a question shows instead, which has to stay as it is.
    asking: Cell<bool>,
    /// Counts the times that details were shown.
    shown: Cell<u32>,
}

struct Entry {
    key: String,
    widget: gtk4::Box,
    head: Row,
    name: gtk4::Label,
    mark: gtk4::Label,
    info: gtk4::Label,
    details: Group,
}

impl Entry {
    fn is_gone(&self) -> bool {
        self.widget.has_css_class("gone")
    }
}

impl Items {
    /// Add the list to a card, and below it the status line and Back. The height is for
    /// 15px text.
    pub fn new(
        card: &Card,
        context: &Context,
        menu: &'static str,
        title: &'static str,
        height: f64,
        owner: Weak<dyn Owner>,
    ) -> Rc<Self> {
        let list = card.list(Height::Fixed(height));
        let (status, back) = (card.status(), Row::back());
        card.add(&back);
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            context: context.clone(),
            menu,
            title,
            owner,
            list,
            status,
            back,
            entries: RefCell::default(),
            opened: RefCell::default(),
            offers: RefCell::default(),
            asking: Cell::default(),
            shown: Cell::default(),
        })
    }

    /// The items' rows and Back.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for entry in &*self.entries.borrow() {
            rows.push(entry.head.clone());
            rows.extend(entry.details.rows());
        }
        rows.push(self.back.clone());
        rows
    }

    /// The key of the open item.
    pub fn opened(&self) -> Option<String> {
        self.opened.borrow().clone()
    }

    pub fn is_asking(&self) -> bool {
        self.asking.get()
    }

    pub fn is_at_top(&self) -> bool {
        self.list.is_at_top()
    }

    pub fn has(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    /// The key of the topmost item.
    pub fn first(&self) -> Option<String> {
        self.entries.borrow().first().map(|entry| entry.key.clone())
    }

    fn find(&self, key: &str) -> Option<Rc<Entry>> {
        let entries = self.entries.borrow();
        entries.iter().find(|entry| entry.key == key).cloned()
    }

    fn is_shown(&self) -> bool {
        self.context.is_open(self.menu)
    }

    /// Select a row, without scrolling to it.
    fn mark(&self, key: &str) {
        if self.is_shown() {
            self.context.mark(key);
        }
    }

    // The items

    /// Show these items. The order counts for new ones.
    pub fn set(&self, items: Vec<Item>) {
        for item in &items {
            let entry = self.find(&item.key).unwrap_or_else(|| self.add(&item.key));
            entry.name.set_text(&item.name);
            entry.mark.set_text(&item.mark);
            entry.info.set_text(&item.info);
        }
        for entry in &*self.entries.borrow() {
            let is_here = items.iter().any(|item| item.key == entry.key);
            set_class(&entry.widget, "gone", !is_here);
        }
        if let Some(entry) = self.opened().and_then(|key| self.find(&key))
            && !self.is_asking()
        {
            if entry.is_gone() {
                self.close();
            } else {
                self.fill(&entry);
            }
        }
        if self.is_shown() {
            self.context.rows_changed();
        }
    }

    /// Have an item, even if it isn't among those shown.
    pub fn keep(&self, item: &Item) {
        if !self.has(&item.key) {
            let entry = self.add(&item.key);
            entry.name.set_text(&item.name);
            entry.mark.set_text(&item.mark);
            entry.info.set_text(&item.info);
        }
    }

    fn add(&self, key: &str) -> Rc<Entry> {
        let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let (mark, name, info) = (mark_label(""), text_label(""), info_label(""));
        line.append(&mark);
        line.append(&name);
        line.append(&info);
        let act = |act: fn(&Self, &str, i32)| {
            let (this, key) = (self.this.clone(), key.to_owned());
            Box::new(move |by| {
                if let Some(items) = this.upgrade() {
                    act(&items, &key, by);
                }
            })
        };
        let toggle = act(|items, key, _| {
            let is_open = items.opened().as_deref() == Some(key);
            items.leave();
            if !is_open {
                items.open(key);
            }
        });
        let uses = Uses {
            activate: Some(Box::new(move || toggle(0))),
            adjust: Some(act(|items, key, by| {
                items.leave();
                if by > 0 {
                    items.open(key);
                }
            })),
            has_buttons: false,
        };
        let head = Row::custom(key, None, line, uses);
        let widget = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let details = self.list.group();
        details.content().add_css_class("mn-details");
        widget.append(head.widget());
        widget.append(details.content());
        head.connect_click(self.list.host());
        self.list.content().append(&widget);
        let entry = Rc::new(Entry {
            key: key.to_owned(),
            widget,
            head,
            name,
            mark,
            info,
            details,
        });
        self.entries.borrow_mut().push(entry.clone());
        entry
    }

    pub fn remove(&self, key: &str) {
        if self.opened().as_deref() == Some(key) {
            self.close();
        }
        if let Some(entry) = self.find(key) {
            self.entries.borrow_mut().retain(|other| other.key != key);
            self.list.content().remove(&entry.widget);
            if self.is_shown() {
                self.context.rows_changed();
            }
        }
    }

    /// Select an item that was just listed, and scroll to it.
    pub fn select(&self, key: &str) {
        self.mark(key);
        if let Some(entry) = self.find(key) {
            self.show_details(&entry);
        }
    }

    /// Remove every item, to list them in a new order.
    pub fn clear(&self) {
        self.close();
        self.entries.take();
        self.list.clear();
        self.list.to_top();
    }

    /// Start as if nothing was shown yet, when the menu opens.
    pub fn reset(&self) {
        self.clear();
        self.say("");
    }

    // An item's details

    pub fn open(&self, key: &str) {
        self.close();
        let entry = self.find(key).filter(|entry| !entry.is_gone());
        let (Some(entry), Some(owner)) = (entry, self.owner.upgrade()) else {
            return;
        };
        if !owner.opens(key) {
            return;
        }
        self.opened.replace(Some(key.to_owned()));
        self.fill(&entry);
        if let Some(first) = entry.details.rows().first() {
            self.mark(first.key());
        }
        self.show_details(&entry);
    }

    /// Close the open item. If it shows a question, that counts as Esc.
    fn leave(&self) {
        if self.is_asking()
            && let Some(owner) = self.owner.upgrade()
        {
            owner.cancelled();
        }
        self.close();
    }

    pub fn close(&self) {
        let Some(key) = self.opened.take() else {
            return;
        };
        self.asking.set(false);
        self.offers.take();
        let Some(entry) = self.find(&key) else {
            return;
        };
        let was_inside = entry.details.rows().iter().any(Row::is_selected);
        entry.details.clear();
        if was_inside {
            self.mark(&key);
        }
        if self.is_shown() {
            self.context.focus_selected(); // or typing would go on
        }
    }

    /// Update the open item's rows, if what they offer has changed.
    fn fill(&self, entry: &Entry) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let details = owner.details(&entry.key);
        let offers = details.iter().filter_map(|detail| match detail {
            Detail::Row(row) => Some((row.key().to_owned(), row.text())),
            Detail::Text(_) => None,
        });
        let offers = Some(offers.collect());
        if *self.offers.borrow() != offers {
            self.offers.replace(offers);
            put(entry, &details);
        }
    }

    /// Show a question below an item instead of what can be done with it. Without
    /// `select`, whatever is selected stays so.
    pub fn ask(&self, key: &str, details: Vec<Detail>, select: bool) {
        let Some(entry) = self.find(key) else {
            return;
        };
        if self.opened().as_deref() != Some(key) {
            self.close();
            self.opened.replace(Some(key.to_owned()));
        }
        self.asking.set(true);
        self.offers.take();
        let was_inside = entry.details.rows().iter().any(Row::is_selected);
        put(&entry, &details);
        let first = entry.details.rows().first().map(|row| row.key().to_owned());
        match first {
            Some(first) if select => self.mark(&first),
            _ if was_inside => self.mark(key),
            _ => {}
        }
        if self.is_shown() {
            self.context.rows_changed();
            self.context.focus_selected();
        }
        self.show_details(&entry);
    }

    /// Scroll to an item and its details, once they have their places.
    fn show_details(&self, entry: &Rc<Entry>) {
        let (this, entry) = (self.this.clone(), Rc::downgrade(entry));
        let number = self.shown.get().wrapping_add(1);
        self.shown.set(number);
        self.list.content().add_tick_callback(move |_, _| {
            let (this, entry) = (this.clone(), entry.clone());
            // GTK drops a position that is set before the layout of this frame.
            glib::idle_add_local_once(move || {
                let is_newest = this
                    .upgrade()
                    .is_some_and(|items| items.shown.get() == number);
                if let Some(entry) = entry.upgrade().filter(|_| is_newest) {
                    if let Some(last) = entry.details.content().last_child() {
                        scroll_to(&last);
                    }
                    scroll_to(entry.head.widget().upcast_ref());
                }
            });
            glib::ControlFlow::Break
        });
    }

    /// For the menu's `key`: Esc ends a question before it closes the menu.
    pub fn key(&self, key: Key) -> bool {
        let is_cancel = key == Key::Escape && self.is_asking();
        if is_cancel && let Some(owner) = self.owner.upgrade() {
            owner.cancelled();
        }
        is_cancel
    }

    // The status line

    pub fn say(&self, text: &str) {
        self.status.set(text);
    }

    /// Tell how something ended, even if the menu was closed since.
    pub fn report(&self, text: &str) {
        self.say(text);
        if !self.is_shown() && !text.is_empty() {
            self.context.notify(self.title, text);
        }
    }
}

fn put(entry: &Entry, details: &[Detail]) {
    entry.details.clear();
    for detail in details {
        match detail {
            Detail::Row(row) => entry.details.add(row),
            Detail::Text(label) => entry.details.content().append(label),
        }
    }
}
