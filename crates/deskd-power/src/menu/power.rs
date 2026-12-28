//! The power menu: battery, power profile, session, and what used the battery most.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use deskd_ui::edge::Along;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Box, Label, Orientation};
use deskd_ui::jobs::{Timer, every};
use deskd_ui::menu::{Card, Context, Menu, NoSettings, Status};
use deskd_ui::rows::{Row, info_label, text_label};

use super::period::{Period, Usage};
use super::profiles::{Profiles, can_hibernate};
use crate::state;

const UPDATE: Duration = Duration::from_secs(1);
const USAGE_LINES: usize = 6;
const NO_PROFILES: &str = "Profiles need tuned-ppd or power-profiles-daemon";

/// (name, text, letter)
const PROFILES: [(&str, &str, char); 3] = [
    ("power-saver", "Power saver", 'p'),
    ("balanced", "Balanced", 'b'),
    ("performance", "Performance", 'f'),
];

/// (key, text, letter, what to ask first, command)
type Session = (
    &'static str,
    &'static str,
    char,
    Option<&'static str>,
    &'static [&'static str],
);
const SESSION: [Session; 6] = [
    ("lock", "Lock", 'l', None, &["hyprlock"]),
    ("suspend", "Suspend", 's', None, &["systemctl", "suspend"]),
    (
        "hibernate",
        "Hibernate",
        'h',
        None,
        &["systemctl", "hibernate"],
    ),
    (
        "logout",
        "Log out",
        'o',
        Some("Log out?"),
        &["hyprctl", "dispatch", "hl.dsp.exit()"],
    ),
    (
        "reboot",
        "Restart",
        'r',
        Some("Restart?"),
        &["systemctl", "reboot"],
    ),
    (
        "shutdown",
        "Shut down",
        'd',
        Some("Shut down?"),
        &["systemctl", "poweroff"],
    ),
];

pub struct PowerMenu {
    this: Weak<Self>,
    context: Context,
    charge: Label,
    details: Label,
    service: OnceCell<Profiles>,
    profiles: Vec<Row>,
    session: Vec<Row>,
    period: Rc<Period>,
    summary: Label,
    /// The programs and their energy.
    usage: Vec<(Label, Label)>,
    all: Row,
    status: OnceCell<Status>,
    back: Row,
    updates: RefCell<Option<Timer>>,
}

impl Menu for PowerMenu {
    const NAME: &'static str = "power";
    const ALONG: Along = Along::End;
    const WIDTH: i32 = 460;
    const CSS: &'static str = super::CSS;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let profiles = PROFILES.map(|(name, text, letter)| {
                let menu = this.clone();
                Row::mark(&key(name), text, "", "", Some(letter), move || {
                    if let Some(menu) = menu.upgrade() {
                        menu.choose(name, text);
                    }
                })
            });
            let session = SESSION.map(|(key, text, letter, question, command)| {
                let context = context.clone();
                Row::action(key, text, Some(letter), question, move || {
                    context.leave_for(command);
                })
            });
            let menu = this.clone();
            let period = Period::new(&context.paths, move |usage| {
                if let Some(menu) = menu.upgrade() {
                    menu.show_usage(&usage);
                }
            });
            let to_all = context.clone();
            Self {
                this: this.clone(),
                context: context.clone(),
                charge: text_label(""),
                details: text_label(""),
                service: OnceCell::new(),
                profiles: profiles.to_vec(),
                session: session.to_vec(),
                period,
                summary: text_label(""),
                usage: (0..USAGE_LINES)
                    .map(|_| (text_label(""), info_label("")))
                    .collect(),
                all: Row::action("usage", "All programs", Some('u'), None, move || {
                    to_all.go_to("usage");
                }),
                status: OnceCell::new(),
                back: Row::back(),
                updates: RefCell::default(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        self.charge.add_css_class("pw-charge");
        self.details.add_css_class("mn-info");
        card.append(&self.charge);
        card.append(&self.details);
        card.title("Profile");
        self.profiles.iter().for_each(|row| card.add(row));
        card.title("Session");
        self.session.iter().for_each(|row| card.add(row));

        card.title("Battery usage");
        card.add(&self.period.row);
        self.summary.add_css_class("mn-info");
        card.append(&self.summary);
        // Always as many lines, so that the card keeps its size.
        for (name, energy) in &self.usage {
            let line = Box::new(Orientation::Horizontal, 10);
            line.add_css_class("pw-usage");
            line.append(name);
            line.append(energy);
            card.append(&line);
        }
        card.add(&self.all);
        let _ = self.status.set(card.status());
        card.add(&self.back);

        let menu = self.this.clone();
        let _ = self.service.set(Profiles::follow(move || {
            if let Some(menu) = menu.upgrade() {
                menu.update();
            }
        }));
    }

    fn rows(&self) -> Vec<Row> {
        let rows = self.profiles.iter().chain(&self.session);
        rows.chain([&self.period.row, &self.all, &self.back])
            .filter(|row| row.is_visible() && row.is_enabled())
            .cloned()
            .collect()
    }

    fn first(&self) -> Option<String> {
        self.active().map(|profile| key(&profile))
    }

    fn opened(&self) {
        self.update();
        self.period.read();
        let menu = self.this.clone();
        can_hibernate(move |can| {
            let Some(menu) = menu.upgrade() else { return };
            for row in menu.session.iter().filter(|row| row.key() == "hibernate") {
                row.set_visible(can);
            }
            menu.rows_changed();
        });
        let menu = self.this.clone();
        self.updates.replace(Some(every(UPDATE, move || {
            if let Some(menu) = menu.upgrade() {
                menu.update();
            }
        })));
    }

    fn closed(&self) {
        self.updates.take();
    }
}

fn key(profile: &str) -> String {
    format!("profile-{profile}")
}

impl PowerMenu {
    fn active(&self) -> Option<String> {
        self.service.get()?.active()
    }

    fn rows_changed(&self) {
        if self.context.is_open(Self::NAME) {
            self.context.rows_changed();
        }
    }

    fn say(&self, text: &str) {
        if let Some(status) = self.status.get() {
            status.set(text);
        }
    }

    fn update(&self) {
        let (charge, details) = state::describe(state::read(&self.context.paths.root).as_ref());
        self.charge.set_text(&charge);
        self.details.set_text(&details);
        let active = self.active();
        for (row, (name, ..)) in self.profiles.iter().zip(PROFILES) {
            row.set_enabled(active.is_some());
            let is_active = active.as_deref() == Some(name);
            row.set_mark(if is_active { "✓" } else { "" });
        }
        let is_said = self.status.get().is_some_and(|s| s.text() == NO_PROFILES);
        match active {
            None => self.say(NO_PROFILES),
            Some(_) if is_said => self.say(""),
            Some(_) => {}
        }
        // A selected profile can't be used anymore if the service stopped.
        if !self.rows().iter().any(Row::is_selected) {
            self.rows_changed();
        }
    }

    fn choose(&self, name: &str, text: &'static str) {
        let Some(service) = self.service.get() else {
            return;
        };
        let menu = self.this.clone();
        service.choose(name, move |result| {
            if let Some(menu) = menu.upgrade() {
                menu.update();
                menu.say(&match result {
                    Ok(()) => format!("Using {text}"),
                    Err(reason) => format!("Couldn't switch to {text}: {reason}"),
                });
            }
        });
    }

    fn show_usage(&self, usage: &Usage) {
        self.summary.set_text(&usage.summary);
        let mut programs = usage.programs.iter();
        for (name, energy) in &self.usage {
            let program = programs.next();
            name.set_text(program.map_or("", |program| &program.name));
            let used = program.map(|program| format!("{:.1} Wh", program.wh));
            energy.set_text(&used.unwrap_or_default());
        }
    }
}
