//! The displays menu. Changes are picked first and applied together. They are undone
//! unless kept in time, by a process of its own; see trial.rs.

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::OsStr;
use std::rc::{Rc, Weak};
use std::time::Duration;

use deskd_core::text::clean;
use deskd_ui::edge::Along;
use deskd_ui::gtk4::Label;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::jobs::{Timer, every};
use deskd_ui::menu::{Card, Context, Menu, Status};
use deskd_ui::rows::{Row, set_class, text_label};
use deskd_ui::{gio, glib};

use crate::monitor::{self, Field, Monitor, State, choices, choose};
use crate::rule::Rules;
use crate::store::Store;
use crate::trial::{APPLIED, CONFIRM_TIME, DONE, KEEP, PROBLEM, SAVED, Then, Trial, UNSAVED};

const CHECK: Duration = Duration::from_secs(2);

pub struct DisplayMenu {
    this: Weak<Self>,
    context: Context,
    store: Store,
    rules: RefCell<Rules>,
    monitors: RefCell<Vec<Monitor>>,
    /// The port of the display shown.
    name: RefCell<Option<String>>,
    /// Its state now, and with the picked changes.
    now: RefCell<State>,
    draft: RefCell<Option<State>>,
    trial: RefCell<Option<Running>>,
    /// What to say once the trial ends.
    outcome: RefCell<String>,
    seconds_left: Cell<u64>,
    countdown: RefCell<Option<Timer>>,
    checks: RefCell<Option<Timer>>,
    asking: Cell<bool>,

    question: OnceCell<Card>,
    settings: OnceCell<Card>,
    status: OnceCell<Status>,
    asked: Label,
    undo: Row,
    keep: Row,
    display: Row,
    about: Label,
    fields: Vec<(Field, Row)>,
    apply: Row,
    turn_on: Row,
    turn_off: Row,
    reset: Row,
    back: Row,
}

/// The process that tries a change.
struct Running {
    program: gio::Subprocess,
    listener: glib::JoinHandle<()>,
}

impl Menu for DisplayMenu {
    const NAME: &'static str = "display";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 520;
    const CSS: &'static str = include_str!("style.css");
    type Config = Rules;

    fn new(context: &Context, rules: Rules) -> Rc<Self> {
        let store = Store::new(context.paths.clone(), context.hypr.clone());
        let menu = Rc::new_cyclic(|this: &Weak<Self>| {
            let act = |key: &str, text: &str, letter: char, act: fn(&Self)| {
                let this = this.clone();
                Row::action(key, text, Some(letter), None, move || {
                    if let Some(menu) = this.upgrade() {
                        act(&menu);
                    }
                })
            };
            let fields = Field::ALL.map(|(field, text)| {
                let this = this.clone();
                let row = Row::choice(text, text, None, move |value| {
                    if let Some(menu) = this.upgrade() {
                        menu.pick(field, value);
                    }
                });
                (field, row)
            });
            let shown = this.clone();
            Self {
                this: this.clone(),
                context: context.clone(),
                store,
                rules: RefCell::new(rules.clone()),
                monitors: RefCell::default(),
                name: RefCell::default(),
                now: RefCell::default(),
                draft: RefCell::default(),
                trial: RefCell::default(),
                outcome: RefCell::default(),
                seconds_left: Cell::default(),
                countdown: RefCell::default(),
                checks: RefCell::default(),
                asking: Cell::default(),
                question: OnceCell::new(),
                settings: OnceCell::new(),
                status: OnceCell::new(),
                asked: text_label(""),
                undo: act("undo", "Undo", 'n', |menu| menu.answer(false)),
                keep: act("keep", "Keep these settings", 'y', |menu| menu.answer(true)),
                display: Row::choice("display", "Display", None, move |name| {
                    if let Some(menu) = shown.upgrade() {
                        menu.show_display(name);
                    }
                }),
                about: text_label(""),
                fields: fields.to_vec(),
                apply: act("apply", "Apply", 'a', |menu| {
                    let draft = menu.draft.borrow().clone();
                    menu.start(draft.unwrap_or_default(), Then::Save);
                }),
                turn_on: act("on", "Turn on", 'o', Self::switch),
                turn_off: act("off", "Turn off", 'o', Self::switch),
                reset: act("reset", "Reset to defaults", 'r', |menu| {
                    menu.start(State::default(), Then::Forget);
                }),
                back: Row::back(),
            }
        });
        // With a mistake in the file, Hyprland keeps what it had.
        if menu.store.load().is_ok() {
            menu.sync(&rules);
        }
        menu
    }

    fn build(self: &Rc<Self>, card: &Card) {
        // First, so that it stays in view at a low resolution.
        let question = card.section();
        question.add_css_class("dp-question");
        self.asked.add_css_class("mn-question");
        question.append(&self.asked);
        question.add(&self.undo);
        question.add(&self.keep);
        let _ = self.question.set(question);

        let settings = card.section();
        settings.add_css_class("dp-settings");
        settings.add(&self.display);
        self.about.add_css_class("mn-info");
        settings.append(&self.about);
        self.fields.iter().for_each(|(_, row)| settings.add(row));
        for row in [&self.apply, &self.turn_on, &self.turn_off, &self.reset] {
            settings.add(row);
        }
        let _ = self.settings.set(settings);
        let _ = self.status.set(card.status());
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        if self.asking.get() {
            return vec![self.undo.clone(), self.keep.clone()];
        }
        let mut rows = Vec::new();
        // Nothing can change during a trial.
        if self.trial.borrow().is_none() && self.monitor().is_some() {
            rows.push(&self.display);
            rows.extend(self.fields.iter().map(|(_, row)| row));
            rows.extend([&self.apply, &self.turn_on, &self.turn_off, &self.reset]);
        }
        rows.push(&self.back);
        rows.retain(|row| row.is_visible() && row.is_enabled());
        rows.into_iter().cloned().collect()
    }

    fn opened(&self) {
        self.name.take();
        self.draft.take();
        self.say("");
        self.ask(false);
        self.read();
        let menu = self.this.clone();
        self.checks.replace(Some(every(CHECK, move || {
            if let Some(menu) = menu.upgrade() {
                menu.check();
            }
        })));
    }

    fn closed(&self) {
        self.checks.take();
        self.countdown.take();
        // The process undoes the change once it can't hear from here.
        if let Some(trial) = self.trial.take() {
            trial.listener.abort();
            close_input(&trial.program);
        }
    }

    fn config_changed(&self, rules: Rules) {
        self.sync(&rules);
        self.rules.replace(rules);
        if self.context.is_open(Self::NAME) && self.trial.borrow().is_none() {
            self.draft.take();
            self.read();
        }
    }
}

impl DisplayMenu {
    fn sync(&self, rules: &Rules) {
        if let Err(error) = self.store.sync(rules) {
            self.context
                .notify("Display settings not applied", &format!("{error:#}"));
        }
    }

    fn say(&self, text: &str) {
        if let Some(status) = self.status.get() {
            status.set(text);
        }
    }

    fn list(&self) -> Vec<Monitor> {
        let hypr = self.context.hypr.as_ref();
        let mut monitors = hypr
            .and_then(|hypr| monitor::all(hypr).ok())
            .unwrap_or_default();
        monitors.sort_by(|a, b| a.name.cmp(&b.name));
        monitors
    }

    fn monitor(&self) -> Option<Monitor> {
        let (monitors, name) = (self.monitors.borrow(), self.name.borrow());
        let mut monitors = monitors.iter();
        monitors
            .find(|monitor| Some(&monitor.name) == name.as_ref())
            .cloned()
    }

    /// Notice displays that are plugged in, unplugged or changed elsewhere.
    fn check(&self) {
        // The focus moves between displays, which changes nothing here.
        let settings = |mut monitors: Vec<Monitor>| {
            monitors
                .iter_mut()
                .for_each(|monitor| monitor.focused = false);
            monitors
        };
        if self.trial.borrow().is_none()
            && settings(self.list()) != settings(self.monitors.borrow().clone())
        {
            self.draft.take();
            self.read();
        }
    }

    fn read(&self) {
        let monitors = self.list();
        self.monitors.replace(monitors);
        if self.monitor().is_none() {
            let monitors = self.monitors.borrow();
            let focused = monitors.iter().find(|monitor| monitor.focused);
            let shown = focused.or(monitors.first());
            self.name.replace(shown.map(|monitor| monitor.name.clone()));
        }
        self.show();
    }

    fn show_display(&self, name: &str) {
        self.name.replace(Some(name.to_owned()));
        self.draft.take();
        self.say("");
        self.show();
    }

    fn show(&self) {
        let monitor = self.monitor();
        if let Some(settings) = self.settings.get() {
            settings.set_visible(monitor.is_some());
        }
        let Some(monitor) = monitor else {
            self.say("Hyprland did not list any displays");
            self.rows_changed();
            return;
        };
        let monitors = self.monitors.borrow().clone();
        let rules = self.rules.borrow();
        let saved = rules.get(&monitor.rule_key(&monitors, &rules));
        let now = monitor.state(&monitors, saved);
        let draft = self.draft.borrow().clone().unwrap_or_else(|| now.clone());

        let names = monitors.iter().map(|m| (m.name.clone(), m.name.clone()));
        self.display.set_options(names.collect(), &monitor.name);
        self.display.set_visible(monitors.len() > 1);
        let about = clean(&monitor.description);
        let about = if about.is_empty() {
            &monitor.name
        } else {
            &about
        };
        let off = if now.off { "  (off)" } else { "" };
        self.about.set_text(&format!("{about}{off}"));

        let current = choices(&monitor, &monitors, &now);
        let mut shown = choices(&monitor, &monitors, &draft);
        for (field, row) in &self.fields {
            let choice = shown.iter().position(|choice| choice.field == *field);
            row.set_visible(choice.is_some());
            if let Some(choice) = choice.map(|at| shown.swap_remove(at)) {
                let before = current.iter().find(|before| before.field == *field);
                let is_changed = before.is_none_or(|before| before.value != choice.value);
                set_class(row.widget(), "changed", is_changed);
                row.set_options(choice.options, &choice.value);
            }
        }
        self.apply.set_enabled(draft != now);
        self.apply.set_visible(!now.off);
        // One display always stays on.
        let has_others = !monitor.others(&monitors).is_empty();
        self.turn_on.set_visible(now.off);
        self.turn_off.set_visible(!now.off && has_others);
        self.reset.set_visible(saved.is_some() && !now.off);
        self.draft.replace(Some(draft));
        self.now.replace(now);
        self.rows_changed();
    }

    fn rows_changed(&self) {
        if self.context.is_open(Self::NAME) {
            self.context.rows_changed();
        }
    }

    fn pick(&self, field: Field, value: &str) {
        let Some(monitor) = self.monitor() else {
            return;
        };
        if let Some(draft) = &mut *self.draft.borrow_mut() {
            draft.rule = choose(&monitor, &draft.rule, field, value);
        }
        self.say("");
        self.show();
    }

    fn switch(&self) {
        let now = self.now.borrow().clone();
        let new = State {
            off: !now.off,
            ..now
        };
        self.start(new, Then::LeaveIt);
    }

    // Trying a change

    fn start(&self, new: State, then: Then) {
        let Some(monitor) = self.monitor() else {
            return;
        };
        if self.trial.borrow().is_some() {
            return;
        }
        let trial = Trial {
            key: monitor.rule_key(&self.monitors.borrow(), &self.rules.borrow()),
            name: monitor.name,
            old: self.now.borrow().clone(),
            new,
            then,
        };
        match self.run(&trial) {
            Ok(running) => {
                self.trial.replace(Some(running));
                self.outcome.replace("Undone".into());
                self.say("Applying…");
                self.enable_settings(false);
                self.rows_changed();
            }
            Err(error) => self.say(&clean(&format!("{error:#}"))),
        }
    }

    fn run(&self, trial: &Trial) -> anyhow::Result<Running> {
        let words = trial.command()?;
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let flags = gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE;
        let program = gio::Subprocess::newv(&words, flags)?;
        let output = program.stdout_pipe().expect("asked for above");
        let lines = gio::DataInputStream::new(&output);
        let menu = self.this.clone();
        let listener = glib::spawn_future_local(async move {
            while let Ok(Some(line)) = lines.read_line_future(glib::Priority::DEFAULT).await {
                let line = String::from_utf8_lossy(&line).into_owned();
                let (what, details) = line.split_once('\t').unwrap_or((&line, ""));
                let Some(menu) = menu.upgrade() else { return };
                match what {
                    APPLIED => {
                        menu.ask(true);
                        // The change can take away the display that this was on.
                        menu.context.show_again();
                    }
                    PROBLEM => {
                        menu.outcome.replace(format!("Undone: {}", clean(details)));
                    }
                    SAVED => {
                        menu.outcome.replace("Saved".into());
                    }
                    UNSAVED => {
                        menu.outcome
                            .replace(format!("Not saved: {}", clean(details)));
                    }
                    DONE => break,
                    _ => {}
                }
            }
            if let Some(menu) = menu.upgrade() {
                menu.finish();
            }
        });
        Ok(Running { program, listener })
    }

    fn finish(&self) {
        self.trial.take();
        self.ask(false);
        self.draft.take();
        // The process may have saved a rule just now.
        if let Ok(rules) = self.store.load() {
            self.rules.replace(rules);
        }
        self.read();
        self.context.select(""); // the first one
        self.say(&self.outcome.take());
    }

    fn enable_settings(&self, on: bool) {
        if let Some(settings) = self.settings.get() {
            settings.set_enabled(on);
        }
    }

    /// Show the question, or hide it.
    fn ask(&self, on: bool) {
        self.countdown.take();
        if let Some(question) = self.question.get() {
            question.set_visible(on);
        }
        self.enable_settings(!on);
        self.back.set_enabled(!on);
        self.asking.set(on);
        if !on {
            return;
        }
        self.say("");
        self.seconds_left.set(CONFIRM_TIME.as_secs());
        self.count();
        let menu = self.this.clone();
        self.countdown
            .replace(Some(every(Duration::from_secs(1), move || {
                if let Some(menu) = menu.upgrade() {
                    menu.seconds_left
                        .set(menu.seconds_left.get().saturating_sub(1));
                    menu.count();
                }
            })));
        self.context.select(self.undo.key());
    }

    fn count(&self) {
        let left = self.seconds_left.get();
        self.asked
            .set_text(&format!("Keep these settings? Undone in {left} s"));
    }

    /// Tell the process, which undoes the change once its input is closed.
    fn answer(&self, keep: bool) {
        if let Some(trial) = &*self.trial.borrow() {
            if keep && let Some(input) = trial.program.stdin_pipe() {
                // If the time is up already, it undoes the change. It tells how it ended.
                let _ = input.write_all(format!("{KEEP}\n").as_bytes(), gio::Cancellable::NONE);
            }
            close_input(&trial.program);
        } else {
            return;
        }
        self.ask(false);
        self.enable_settings(false); // until it is done
        self.rows_changed();
        self.say(if keep { "Saving…" } else { "Undoing…" });
    }
}

fn close_input(program: &gio::Subprocess) {
    if let Some(input) = program.stdin_pipe() {
        let _ = input.close(gio::Cancellable::NONE);
    }
}
