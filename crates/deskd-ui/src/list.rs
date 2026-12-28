//! A list of rows that scrolls once it gets too long.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use deskd_core::look::Look;
use gtk4::prelude::*;

use crate::Host;
use crate::menu::{Card, Status};
use crate::rows::Row;

/// The longest a list gets, as a part of the screen below the bar.
const LONGEST: f64 = 0.6;

/// Lists have a fixed height, so that the card doesn't resize while they change.
#[derive(Clone, Copy)]
pub enum Height {
    /// For 15px text.
    Fixed(f64),
    /// This many of its rows, even while some are hidden. None: all of them.
    Rows(Option<usize>),
}

#[derive(Clone)]
pub struct List(Rc<Inner>);

struct Inner {
    host: Weak<Host>,
    scroller: gtk4::ScrolledWindow,
    content: gtk4::Box,
    rows: RefCell<Vec<Row>>,
    height: Cell<Height>,
}

impl List {
    pub(crate) fn new(host: Weak<Host>, height: Height) -> Self {
        let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let scroller = gtk4::ScrolledWindow::builder()
            .child(&content)
            .focusable(false)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        scroller.add_css_class("mn-list");
        Self(Rc::new(Inner {
            host,
            scroller,
            content,
            rows: RefCell::default(),
            height: Cell::new(height),
        }))
    }

    pub(crate) fn widget(&self) -> &gtk4::ScrolledWindow {
        &self.0.scroller
    }

    /// The box with the rows, for menus that arrange them in another way.
    pub fn content(&self) -> &gtk4::Box {
        &self.0.content
    }

    pub fn add(&self, row: &Row) {
        self.0.content.append(row.widget());
        self.adopt(row);
    }

    /// Add a row that already has its place inside the list.
    pub fn adopt(&self, row: &Row) {
        row.connect_click(self.0.host.clone());
        self.0.rows.borrow_mut().push(row.clone());
    }

    /// Remove everything.
    pub fn clear(&self) {
        while let Some(child) = self.0.content.first_child() {
            self.0.content.remove(&child);
        }
        self.0.rows.borrow_mut().clear();
    }

    /// The rows that aren't hidden.
    pub fn rows(&self) -> Vec<Row> {
        let rows = self.0.rows.borrow();
        rows.iter()
            .filter(|row| row.is_visible())
            .cloned()
            .collect()
    }

    pub fn all_rows(&self) -> Vec<Row> {
        self.0.rows.borrow().clone()
    }

    /// Hide the rows that a search doesn't find.
    pub fn search(&self, text: &str) {
        for row in &*self.0.rows.borrow() {
            row.set_visible(row.matches(text));
        }
        self.to_top();
    }

    pub fn to_top(&self) {
        self.0.scroller.vadjustment().set_value(0.0);
    }

    pub fn set_height(&self, height: Height) {
        self.0.height.set(height);
    }

    /// Fit it to the text size, below `space` pixels in total.
    pub(crate) fn fit(&self, look: &Look, space: i32) {
        let wanted = match self.0.height.get() {
            Height::Fixed(height) => look.px(height),
            Height::Rows(shown) => {
                let rows = self.0.rows.borrow();
                let one = rows.iter().map(|row| {
                    let measure = row.widget().measure(gtk4::Orientation::Vertical, -1);
                    measure.1 + row.widget().margin_bottom()
                });
                let count = shown.unwrap_or(rows.len()).min(rows.len());
                one.max().unwrap_or(0) * count as i32
            }
        };
        self.set_pixels(wanted, space);
    }

    pub(crate) fn set_pixels(&self, height: i32, space: i32) {
        let height = height.min((f64::from(space) * LONGEST) as i32);
        let scroller = &self.0.scroller;
        scroller.set_min_content_height(-1); // it may never be more than the maximum
        scroller.set_max_content_height(height.max(1));
        scroller.set_min_content_height(height.max(1));
    }
}

/// Scroll until a widget shows, if it is in something that scrolls.
pub(crate) fn scroll_to(widget: &gtk4::Widget) {
    let scroller = widget
        .ancestor(gtk4::ScrolledWindow::static_type())
        .and_downcast::<gtk4::ScrolledWindow>();
    // A box doesn't scroll by itself, so the scroller put a viewport around it.
    let content = scroller
        .as_ref()
        .and_then(|scroller| scroller.child())
        .and_downcast::<gtk4::Viewport>()
        .and_then(|viewport| viewport.child());
    if let (Some(scroller), Some(content)) = (scroller, content)
        && let Some(place) = widget.compute_bounds(&content)
    {
        let (top, height) = (f64::from(place.y()), f64::from(place.height()));
        scroller.vadjustment().clamp_page(top, top + height);
    }
}

/// A list with a search line, a status line and Back: all of a menu where typing finds
/// what to choose.
pub struct Picker {
    pub list: List,
    pub status: Status,
    back: Row,
    /// Whether Back shows. The first menu has none.
    has_back: bool,
}

impl Picker {
    pub fn new(card: &Card, has_back: bool) -> Self {
        card.search();
        // Sized for every row, so that the card keeps its size while searching.
        let list = card.list(Height::Rows(None));
        let (status, back) = (card.status(), Row::back());
        if has_back {
            card.add(&back);
        }
        Self {
            list,
            status,
            back,
            has_back,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut rows = self.list.rows();
        if self.has_back {
            rows.push(self.back.clone());
        }
        rows
    }

    /// For the menu's `searched`.
    pub fn searched(&self, text: &str) {
        self.list.search(text);
        let nothing = self.list.rows().is_empty() && !text.is_empty();
        self.status.set(if nothing { "Nothing found" } else { "" });
    }
}
