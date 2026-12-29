//! The menu for the CPU and for the memory: how much is used, and the processes that use
//! the most. One can be selected with a click or the arrow keys, and ended with the button
//! or Delete. Typing finds others.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use deskd_core::text::has_words;
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{
    Align, Box, Button, EventControllerMotion, GestureClick, Label, Orientation, ProgressBar,
};
use deskd_ui::jobs::{Timer, after, background, every};
use deskd_ui::list::{Height, List, scroll_to};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::{Row, set_class, text_label};

use crate::control;
use crate::label::label as process_label;
use crate::stats::Process;

pub const UPDATE: Duration = Duration::from_secs(2);
/// How many processes are listed, and how many show without scrolling.
const ROWS: usize = 60;
const SHOWN_ROWS: f64 = 12.0;
/// As in style.css.
const ROW_HEIGHT: f64 = 24.0;

/// How long the button waits for the second press.
const CONFIRM_TIME: Duration = Duration::from_secs(4);
/// A second press before this belongs to a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const END_CHECK: Duration = Duration::from_millis(250);
/// After this, a process that still runs can be ended by force.
const PATIENCE: Duration = Duration::from_secs(3);
const HINT: &str = "Select a process to end it";

/// What a menu is about.
pub trait Subject: 'static {
    /// What is read from the system.
    type Data: Send + 'static;

    const NAME: &'static str;
    const TITLE: &'static str;
    /// The time from the first reading to the next.
    const FIRST: Duration;

    fn new(root: &Path) -> Self;
    /// Add what goes between the bar and the processes.
    fn build(&self, card: &Card);
    /// Runs on another thread, as it can take a while.
    fn read(root: &Path) -> Result<Self::Data>;
    fn processes(data: &Self::Data) -> &[Process];
    /// What to show at the first reading after opening.
    fn start(&self, data: Self::Data) -> Reading;
    fn update(&self, data: Self::Data) -> Reading;
}

/// The names to show for processes, by their ids, with the names that the kernel had.
type Names = HashMap<(i32, u64), (String, String)>;

/// Name these processes. Known names stay, so that only new processes are looked at.
fn names(root: &Path, processes: &[Process], known: &Names) -> Names {
    let name = |process: &Process| {
        let known = known.get(&process.id());
        let known = known.filter(|(name, _)| *name == process.name).cloned();
        known.unwrap_or_else(|| (process.name.clone(), process_label(root, process)))
    };
    let names = processes
        .iter()
        .map(|process| (process.id(), name(process)));
    names.collect()
}

pub struct Reading {
    pub total: String,
    pub percent: f64,
    /// How much each process uses, the most first.
    pub processes: Vec<(String, Process)>,
}

/// How far ending the selected process got.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Idle,
    Confirm,
    Ending,
    Force,
}

struct ProcessRow {
    row: Box,
    name: Label,
    pid: Label,
    amount: Label,
}

pub struct SystemMenu<S: Subject> {
    this: Weak<Self>,
    context: Context,
    root: PathBuf,
    subject: S,
    total: Label,
    bar: ProgressBar,
    list: RefCell<Option<List>>,
    rows: Vec<ProcessRow>,
    status: Label,
    button: Button,
    /// All processes at the last reading, with how much they use.
    all: RefCell<Vec<(String, Process)>>,
    names: RefCell<Arc<Names>>,
    /// Counts the openings, so that a reading for an earlier one doesn't matter.
    opening: Cell<u32>,
    search: RefCell<String>,
    /// Whether it says that nothing was found.
    is_missing: Cell<bool>,
    /// The process in each filled row.
    shown: RefCell<Vec<Process>>,
    selected: RefCell<Option<Process>>,
    /// Kept, as a process that ended has no command to tell it from.
    selected_name: RefCell<String>,
    can_end: Cell<bool>,
    stage: Cell<(Stage, Instant)>,
    stage_timer: RefCell<Option<Timer>>,
    updates: RefCell<Option<Timer>>,
    /// Where the pointer was seen last, and whether it moved on the list.
    pointer: Cell<Option<(f64, f64)>>,
    pointer_on_list: Cell<bool>,
}

impl<S: Subject> Menu for SystemMenu<S> {
    const NAME: &'static str = S::NAME;
    const ALONG: Along = Along::End;
    const WIDTH: i32 = 460;
    const CSS: &'static str = include_str!("style.css");
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        let button = Button::builder().focusable(false).build();
        button.add_css_class("sys-end");
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            context: context.clone(),
            root: context.paths.root.clone(),
            subject: S::new(&context.paths.root),
            total: right("sys-total"),
            bar: bar("sys-bar"),
            list: RefCell::default(),
            rows: (0..ROWS).map(|_| ProcessRow::new()).collect(),
            status: detail(),
            button,
            all: RefCell::default(),
            names: RefCell::default(),
            opening: Cell::default(),
            search: RefCell::default(),
            is_missing: Cell::default(),
            shown: RefCell::default(),
            selected: RefCell::default(),
            selected_name: RefCell::default(),
            can_end: Cell::new(false),
            stage: Cell::new((Stage::Idle, Instant::now())),
            stage_timer: RefCell::default(),
            updates: RefCell::default(),
            pointer: Cell::default(),
            pointer_on_list: Cell::default(),
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        let head = Box::new(Orientation::Horizontal, 0);
        let title = Label::new(Some(S::TITLE));
        title.add_css_class("sys-title");
        self.total.set_hexpand(true);
        head.append(&title);
        head.append(&self.total);
        card.append(&head);
        card.append(&self.bar);
        self.subject.build(card);

        let line = Box::new(Orientation::Vertical, 0);
        line.add_css_class("sys-line");
        card.append(&line);
        card.search();
        let list = card.list(Height::Fixed(ROW_HEIGHT * SHOWN_ROWS));
        for (number, row) in self.rows.iter().enumerate() {
            let click = GestureClick::new();
            let menu = self.this.clone();
            click.connect_pressed(move |_, _, _, _| {
                let Some(menu) = menu.upgrade() else { return };
                let process = menu.shown.borrow().get(number).cloned();
                if process.is_some() {
                    menu.select(process, HINT);
                }
            });
            row.row.add_controller(click);
            list.content().append(&row.row);
        }
        self.watch_pointer(list.content());
        self.list.replace(Some(list));

        let foot = Box::new(Orientation::Horizontal, 14);
        foot.add_css_class("sys-foot");
        foot.append(&self.status);
        foot.append(&self.button);
        let menu = self.this.clone();
        self.button.connect_clicked(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.act();
            }
        });
        card.append(&foot);
        self.select(None, HINT);
    }

    /// None: the processes aren't always in use, and can move.
    fn rows(&self) -> Vec<Row> {
        vec![]
    }

    fn opened(&self) {
        self.pointer.set(None);
        self.pointer_on_list.set(false);
        self.shown.take();
        self.all.take();
        self.names.take();
        self.search.take();
        if let Some(list) = &*self.list.borrow() {
            list.to_top();
        }
        self.select(None, HINT);
        self.total.set_text("…");
        self.bar.set_fraction(0.0);
        self.show_processes();
        self.opening.set(self.opening.get().wrapping_add(1));
        self.read(true);
    }

    fn closed(&self) {
        self.updates.take();
        self.opening.set(self.opening.get().wrapping_add(1));
        self.set_stage(Stage::Idle); // so that nothing happens while it is closed
    }

    fn searched(&self, text: &str) {
        if *self.search.borrow() == text {
            return; // as the menu opens
        }
        self.search.replace(text.to_owned());
        let selected = self.selected.borrow().clone();
        // One that isn't listed must not be ended by mistake.
        if selected.is_none_or(|selected| !self.is_wanted(&selected)) {
            self.select(None, HINT);
        }
        if let Some(list) = &*self.list.borrow() {
            list.to_top();
        }
        self.shown.take();
        self.show_processes();
        self.note_missing();
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        match key {
            Key::Up => self.step(-1),
            Key::Down => self.step(1),
            Key::Delete | Key::KP_Delete => {
                if !self.context.is_repeat(key) {
                    self.act();
                }
            }
            _ => return false,
        }
        true
    }
}

impl<S: Subject> SystemMenu<S> {
    fn watch_pointer(&self, list: &Box) {
        let motion = EventControllerMotion::new();
        let menu = self.this.clone();
        motion.connect_motion(move |motion, _, _| {
            // On the window, as the list moves while the menu slides open.
            let place = motion.current_event().and_then(|event| event.position());
            let Some(menu) = menu.upgrade() else { return };
            // The first event only says where the pointer already was.
            let before = menu.pointer.replace(place);
            if before.is_some() && before != place {
                menu.pointer_on_list.set(true);
            }
        });
        let menu = self.this.clone();
        motion.connect_leave(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.pointer_on_list.set(false);
            }
        });
        list.add_controller(motion);
    }

    /// Read everything on another thread, show it, and do so again after a while.
    fn read(&self, is_first: bool) {
        let (root, known) = (self.root.clone(), self.names.borrow().clone());
        let (menu, opening) = (self.this.clone(), self.opening.get());
        background(
            move || {
                let data = S::read(&root)?;
                let names = names(&root, S::processes(&data), &known);
                anyhow::Ok((data, names))
            },
            move |result| {
                let menu = menu.upgrade();
                let Some(menu) = menu.filter(|menu| menu.opening.get() == opening) else {
                    return;
                };
                menu.update(result.map(|(data, names)| {
                    menu.names.replace(Arc::new(names));
                    if is_first {
                        menu.subject.start(data)
                    } else {
                        menu.subject.update(data)
                    }
                }));
                let this = menu.this.clone();
                let time = if is_first { S::FIRST } else { UPDATE };
                menu.updates.replace(Some(after(time, move || {
                    if let Some(menu) = this.upgrade() {
                        menu.read(false);
                    }
                })));
            },
        );
    }

    fn update(&self, reading: Result<Reading>) {
        self.show(reading);
        let ended = |process: &Process| !control::is_running(&self.root, process);
        let selected = self.selected.borrow().clone();
        if selected.as_ref().is_some_and(ended) && self.stage.get().0 != Stage::Ending {
            self.finish("has exited");
        }
    }

    fn show(&self, reading: Result<Reading>) {
        let reading = match reading {
            Ok(reading) => reading,
            Err(error) => {
                self.status.set_text(&format!("{error:#}"));
                return;
            }
        };
        self.total.set_text(&reading.total);
        let percent = reading.percent;
        self.bar.set_fraction(percent / 100.0);
        set_class(&self.bar, "hot", (80.0..92.0).contains(&percent));
        set_class(&self.bar, "critical", percent >= 92.0);
        let had_none = self.all.replace(reading.processes).is_empty();
        self.show_processes();
        if had_none {
            self.note_missing(); // the search can be older than the first processes
        }
    }

    /// Tell if the search finds nothing.
    fn note_missing(&self) {
        if self.shown.borrow().is_empty() && !self.all.borrow().is_empty() {
            self.select(None, "Nothing found");
            self.is_missing.set(true);
        }
    }

    fn name(&self, process: &Process) -> String {
        let names = self.names.borrow();
        let known = names.get(&process.id());
        known.map_or_else(
            || process_label(&self.root, process),
            |(_, name)| name.clone(),
        )
    }

    /// The list keeps its order while it is in use, and what ended in it is dimmed.
    fn show_processes(&self) {
        let now = self.all.borrow();
        let shown = self.shown.take();
        let rows: Vec<(Option<String>, Process)> = if self.is_in_use() && !shown.is_empty() {
            let amount = |old: &Process| now.iter().find(|(_, process)| process.is_same(old));
            shown
                .into_iter()
                .map(|old| (amount(&old).map(|(amount, _)| amount.clone()), old))
                .collect()
        } else {
            let now = now.iter().filter(|(_, process)| self.is_wanted(process));
            now.take(ROWS)
                .map(|(amount, process)| (Some(amount.clone()), process.clone()))
                .collect()
        };
        for (number, row) in self.rows.iter().enumerate() {
            row.row.set_visible(number < rows.len());
        }
        for (row, (amount, process)) in self.rows.iter().zip(&rows) {
            // One that ended keeps the name it had.
            if amount.is_some() {
                row.name.set_text(&self.name(process));
            }
            row.pid.set_text(&process.pid.to_string());
            row.amount.set_text(amount.as_deref().unwrap_or("–"));
            set_class(&row.row, "gone", amount.is_none());
        }
        let rows = rows.into_iter().map(|(_, process)| process);
        self.shown.replace(rows.collect());
        if self.is_missing.get() && !self.shown.borrow().is_empty() {
            self.select(None, HINT); // it has started since
        }
        self.mark_selected();
    }

    /// Whether the search is for this process, by its name or number.
    fn is_wanted(&self, process: &Process) -> bool {
        let search = self.search.borrow();
        let text = || format!("{} {}", self.name(process), process.pid);
        search.is_empty() || has_words(&text(), &search)
    }

    fn is_in_use(&self) -> bool {
        let list = self.list.borrow();
        self.pointer_on_list.get()
            || self.selected.borrow().is_some()
            || list.as_ref().is_some_and(|list| !list.is_at_top())
    }

    /// The row of the selected process, if it is listed.
    fn selected_row(&self) -> Option<usize> {
        let selected = self.selected.borrow();
        let selected = selected.as_ref()?;
        let shown = self.shown.borrow();
        shown.iter().position(|process| process.is_same(selected))
    }

    fn mark_selected(&self) {
        let selected = self.selected_row();
        for (number, row) in self.rows.iter().enumerate() {
            set_class(&row.row, "selected", selected == Some(number));
        }
    }

    fn step(&self, by: isize) {
        let shown = self.shown.borrow().clone();
        let Some(last) = shown.len().checked_sub(1) else {
            return;
        };
        let to = match self.selected_row() {
            Some(row) => row.saturating_add_signed(by).min(last),
            None if by > 0 => 0,
            None => last,
        };
        self.select(Some(shown[to].clone()), HINT);
        scroll_to(self.rows[to].row.upcast_ref());
    }

    /// Select a process, or none and show a note instead.
    fn select(&self, process: Option<Process>, note: &str) {
        let mut text = note.to_owned();
        let mut blocker = None;
        if let Some(process) = &process {
            let name = self.name(process);
            text = format!("{name}, {}", process.pid);
            self.selected_name.replace(name);
            blocker = control::blocker(&self.root, process);
        }
        if let Some(blocker) = blocker {
            text += &format!(": {blocker}");
        }
        self.status.set_text(&text);
        self.is_missing.set(false);
        self.can_end.set(process.is_some() && blocker.is_none());
        self.selected.replace(process);
        self.set_stage(Stage::Idle);
        self.mark_selected();
    }

    fn set_stage(&self, stage: Stage) {
        self.stage.set((stage, Instant::now()));
        let menu = self.this.clone();
        let call = move |act: fn(&Self)| {
            if let Some(menu) = menu.upgrade() {
                act(&menu);
            }
        };
        self.stage_timer.replace(match stage {
            Stage::Confirm => Some(after(CONFIRM_TIME, move || {
                call(|menu| menu.set_stage(Stage::Idle));
            })),
            Stage::Ending => Some(every(END_CHECK, move || call(Self::check_ending))),
            Stage::Idle | Stage::Force => None,
        });
        self.button.set_label(match stage {
            Stage::Idle => "End task",
            Stage::Confirm => "Confirm",
            Stage::Ending => "Ending…",
            Stage::Force => "Force stop",
        });
        self.button
            .set_sensitive(self.can_end.get() && stage != Stage::Ending);
        let is_danger = matches!(stage, Stage::Confirm | Stage::Force);
        set_class(&self.button, "danger", is_danger);
    }

    /// Take the next step to end the selected process.
    fn act(&self) {
        let (stage, since) = self.stage.get();
        let Some(process) = self.selected.borrow().clone() else {
            return;
        };
        if !self.can_end.get() || stage == Stage::Ending {
            return;
        }
        if stage == Stage::Idle {
            self.set_stage(Stage::Confirm);
            return;
        }
        if since.elapsed() < DOUBLE_CLICK {
            return;
        }
        match control::stop(&self.root, &process, stage == Stage::Force) {
            Ok(()) => self.set_stage(Stage::Ending),
            Err(reason) => {
                let name = self.selected_name.borrow().clone();
                self.select(None, &format!("{name}: {reason}"));
            }
        }
    }

    /// Say what became of the selected process, and select none.
    fn finish(&self, what: &str) {
        let name = self.selected_name.borrow().clone();
        self.select(None, &format!("{name} {what}"));
    }

    fn check_ending(&self) {
        let Some(process) = self.selected.borrow().clone() else {
            return;
        };
        if !control::is_running(&self.root, &process) {
            self.finish("ended");
        } else if self.stage.get().1.elapsed() >= PATIENCE {
            self.set_stage(Stage::Force);
        }
    }
}

impl ProcessRow {
    fn new() -> Self {
        let row = Box::new(Orientation::Horizontal, 14);
        row.add_css_class("sys-row");
        let name = text_label("");
        name.add_css_class("sys-name");
        let (pid, amount) = (right("sys-pid"), right("sys-value"));
        amount.set_width_chars(6);
        for label in [&name, &pid, &amount] {
            row.append(label);
        }
        Self {
            row,
            name,
            pid,
            amount,
        }
    }
}

fn right(class: &str) -> Label {
    let label = Label::builder().xalign(1.0).build();
    label.add_css_class(class);
    label
}

pub fn detail() -> Label {
    let label = text_label("");
    label.add_css_class("mn-info");
    label
}

pub fn bar(class: &str) -> ProgressBar {
    let bar = ProgressBar::builder()
        .hexpand(true)
        .valign(Align::Center)
        .build();
    bar.add_css_class(class);
    bar
}
