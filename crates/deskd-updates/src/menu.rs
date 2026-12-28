//! The updates menu. Ticked packages are installed. Leaving one unticked holds it, so
//! that automatic updates skip it too, until it is released.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};
use std::time::{Duration, SystemTime};

use deskd_core::command::exists;
use deskd_core::text::clean;
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Box as Line, Label, Orientation, TextView, WrapMode};
use deskd_ui::jobs::{Timer, after, background};
use deskd_ui::list::{Height, List};
use deskd_ui::menu::{Arrow, Card, Context, Menu, NoSettings, Status};
use deskd_ui::rows::{Row, Uses, info_label, mark_label, text_label};
use jiff::tz::TimeZone;

use crate::packages::{Package, Source, action_text, plan};
use crate::past::{Kind, Past, decode};
use crate::programs::{Updates, deskd};

/// How often to look whether a running update has ended.
const RUNNING: Duration = Duration::from_secs(3);
const TEXT: &str = "text";

/// The updates of a source. None: its check failed.
type Found = Option<Vec<Package>>;

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Available,
    Held,
    Past,
    /// What a notification was about.
    Details,
}

/// A row that shows one kind of list once it is selected. Left and Right switch between
/// the options, and Enter goes into the list.
struct View {
    shown: Shown,
    title: &'static str,
    options: Vec<&'static str>,
    option: Cell<usize>,
    row: Row,
    mark: Label,
    choice: Label,
}

impl View {
    fn new(
        menu: &Weak<UpdatesMenu>,
        shown: Shown,
        letter: char,
        (text, title): (&str, &'static str),
        options: Vec<&'static str>,
    ) -> Self {
        let line = Line::new(Orientation::Horizontal, 10);
        let (mark, choice) = (mark_label(""), info_label(""));
        line.append(&mark);
        line.append(&text_label(text));
        line.append(&choice);
        line.append(&info_label(&letter.to_uppercase().to_string()));
        let (enter, turn) = (menu.clone(), menu.clone());
        let uses = Uses {
            activate: Some(Box::new(move || {
                if let Some(menu) = enter.upgrade() {
                    menu.enter(shown);
                }
            })),
            adjust: Some(Box::new(move |by| {
                if let Some(menu) = turn.upgrade() {
                    menu.view(shown).turn(by);
                    menu.show(shown);
                }
            })),
            // A click selects it, which shows it.
            has_buttons: true,
        };
        let key = text.to_lowercase().replace(' ', "-");
        Self {
            shown,
            title,
            options,
            option: Cell::new(0),
            row: Row::custom(&key, Some(letter), line, uses),
            mark,
            choice,
        }
    }

    fn turn(&self, by: i32) {
        if self.options.is_empty() {
            return;
        }
        let to = (self.option.get() as i32 + by).rem_euclid(self.options.len() as i32);
        self.option.set(to as usize);
        self.choice
            .set_text(&format!("{}  ‹ ›", self.options[to as usize]));
    }
}

/// A package with its row.
struct Listed {
    package: Package,
    tick: Label,
    note: Label,
}

impl Listed {
    fn show(&self, releasing: bool) {
        let Package {
            ticked,
            held,
            fixed,
            ..
        } = self.package;
        self.tick
            .set_text(if ticked { "\u{f046}" } else { "\u{f096}" });
        self.note.set_text(match (releasing || ticked, held) {
            _ if fixed => "held elsewhere",
            (true, _) => self.package.source.name(),
            (false, true) => "held",
            (false, false) => "will be held",
        });
    }
}

pub struct UpdatesMenu {
    this: Weak<Self>,
    context: Context,
    updates: Updates,
    shown: Cell<Shown>,
    /// The number of the newest load, to drop what older ones find.
    load: Cell<u32>,
    /// What each source has.
    found: RefCell<BTreeMap<Source, Found>>,
    /// The sources being checked, for the check with this number.
    asked: RefCell<BTreeSet<Source>>,
    check: Cell<u32>,
    listed: RefCell<Vec<Listed>>,
    waiting: RefCell<Option<Timer>>,
    /// Automatic updates of the distribution that are on.
    others: Cell<Option<&'static str>>,

    auto: Row,
    views: [View; 3],
    title: Label,
    list: OnceCell<List>,
    status: OnceCell<Status>,
    apply: Row,
    apply_text: Label,
    back: Row,
}

impl Menu for UpdatesMenu {
    const NAME: &'static str = "updates";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 680;
    const CSS: &'static str = include_str!("style.css");
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let (switch, apply) = (this.clone(), this.clone());
            let line = Line::new(Orientation::Horizontal, 10);
            let apply_text = text_label("");
            line.append(&apply_text);
            line.append(&info_label("I"));
            let uses = Uses {
                activate: Some(Box::new(move || {
                    if let Some(menu) = apply.upgrade() {
                        menu.apply();
                    }
                })),
                ..Uses::default()
            };
            let updates = Updates::new(&context.paths);
            let names: Vec<&str> = updates.sources.iter().map(|source| source.name()).collect();
            let options = if names.len() > 1 {
                [&["Everything"], &names[..]].concat()
            } else {
                Vec::new() // there is nothing to filter
            };
            let options = (options, [&names[..], &["Last log"]].concat());
            Self {
                this: this.clone(),
                context: context.clone(),
                updates,
                shown: Cell::new(Shown::Available),
                load: Cell::default(),
                found: RefCell::default(),
                asked: RefCell::default(),
                check: Cell::default(),
                listed: RefCell::default(),
                waiting: RefCell::default(),
                others: Cell::default(),
                auto: Row::toggle("auto", "Automatic updates", move |on| {
                    if let Some(menu) = switch.upgrade() {
                        menu.leave_for(&["update-auto", if on { "true" } else { "false" }]);
                    }
                }),
                views: [
                    View::new(
                        this,
                        Shown::Available,
                        'u',
                        ("Updates", "Available updates"),
                        options.0,
                    ),
                    View::new(
                        this,
                        Shown::Held,
                        'h',
                        ("Held packages", "Held packages"),
                        Vec::new(),
                    ),
                    View::new(
                        this,
                        Shown::Past,
                        'p',
                        ("Past updates", "Past updates"),
                        options.1,
                    ),
                ],
                title: Label::builder().xalign(0.0).build(),
                list: OnceCell::new(),
                status: OnceCell::new(),
                apply: Row::custom("apply", Some('i'), line, uses),
                apply_text,
                back: Row::back(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.add(&self.auto);
        self.auto.set_visible(self.updates.can_be_automatic());
        self.views.iter().for_each(|view| card.add(&view.row));
        self.title.add_css_class("mn-title");
        card.append(&self.title);
        let _ = self.list.set(card.list(Height::Fixed(380.0)));
        let _ = self.status.set(card.status());
        card.add(&self.apply);
        card.add(&self.back);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![self.auto.clone()];
        rows.extend(self.views.iter().map(|view| view.row.clone()));
        rows.extend(self.list().rows());
        rows.extend([self.apply.clone(), self.back.clone()]);
        rows.retain(|row| row.is_enabled() && row.is_visible());
        rows
    }

    fn first(&self) -> Option<String> {
        Some(self.views[0].row.key().to_owned())
    }

    fn opened(&self) {
        self.forget();
        for view in &self.views {
            view.option.set(0);
            view.turn(0);
        }
        self.auto.set_enabled(false); // until its state is known
        let (updates, menu) = (self.updates.clone(), self.this.clone());
        background(
            move || (updates.is_automatic(), updates.others()),
            move |(on, others)| {
                if let Some(menu) = menu.upgrade() {
                    menu.auto.set_on(on);
                    menu.auto.set_enabled(true);
                    menu.others.set(others);
                    // Not while an update runs, which the text then says.
                    let is_checking = !menu.asked.borrow().is_empty();
                    if is_checking && menu.shown.get() == Shown::Available {
                        menu.say_progress();
                    }
                }
            },
        );
        self.show(Shown::Available);
    }

    fn opened_for(&self, what: &str) -> bool {
        let Some(details) = decode(what) else {
            return false;
        };
        self.start(Shown::Details, "What changed");
        let updates = self.updates.clone();
        self.load_text(true, move || (None, updates.lines(&details)));
        true
    }

    fn closed(&self) {
        self.load.set(self.load.get().wrapping_add(1));
        self.forget();
        self.waiting.take();
        self.clear();
    }

    fn moved_to(&self, row: &Row) {
        let view = self.views.iter().find(|view| view.row == *row);
        if let Some(view) = view.filter(|view| view.shown != self.shown.get()) {
            self.show(view.shown);
        }
    }

    fn beside(&self, row: &Row, arrow: Arrow) -> Option<String> {
        // Up from the list returns to its own view. The row above it is the last view,
        // which would replace the list.
        let is_first = self.list().rows().first() == Some(row);
        let has_more = row.key() == TEXT && !self.list().is_at_top();
        let view = self.views.iter().find(|v| v.shown == self.shown.get())?;
        (arrow == Arrow::Up && is_first && !has_more).then(|| view.row.key().to_owned())
    }

    fn key(&self, row: Option<&Row>, key: Key) -> bool {
        let part = match key {
            Key::Up => -0.15,
            Key::Down => 0.15,
            Key::Page_Up => -0.9,
            Key::Page_Down => 0.9,
            _ => return false,
        };
        row.is_some_and(|row| row.key() == TEXT) && self.list().scroll_by(part)
    }
}

impl UpdatesMenu {
    fn list(&self) -> &List {
        self.list.get().expect("the menu is built")
    }

    fn view(&self, shown: Shown) -> &View {
        let view = self.views.iter().find(|view| view.shown == shown);
        view.expect("each has a row")
    }

    fn say(&self, text: &str) {
        if let Some(status) = self.status.get() {
            status.set(text);
        }
    }

    /// Close first, as the question for the password would open behind the menu.
    fn leave_for(&self, words: &[&str]) {
        match deskd() {
            Ok(deskd) => self
                .context
                .leave_for(&[&[deskd.as_str(), "run"], words].concat()),
            Err(error) => self.say(&clean(&format!("{error:#}"))),
        }
    }

    fn clear(&self) {
        self.listed.take();
        self.list().clear();
        self.list().to_top();
    }

    /// Empty the list for something else.
    fn start(&self, shown: Shown, title: &str) {
        self.load.set(self.load.get().wrapping_add(1));
        self.waiting.take();
        self.shown.set(shown);
        for view in &self.views {
            view.mark
                .set_text(if view.shown == shown { "✓" } else { "" });
        }
        self.title.set_text(title);
        self.say("");
        self.clear();
        self.show_action();
    }

    fn show(&self, shown: Shown) {
        let view = self.view(shown);
        self.start(shown, view.title);
        match shown {
            Shown::Available => self.show_available(),
            Shown::Held => self.load_held(),
            Shown::Past | Shown::Details => {
                let kind = match self.updates.sources.get(view.option.get()) {
                    Some(Source::System) => Kind::System,
                    Some(Source::Flatpak) => Kind::Flatpak,
                    None => Kind::Log,
                };
                let updates = self.updates.clone();
                self.load_text(false, move || updates.last(kind));
            }
        }
    }

    /// Enter on a view goes into its list.
    fn enter(&self, shown: Shown) {
        if shown != self.shown.get() {
            self.show(shown);
        } else if let Some(first) = self.list().rows().first() {
            self.context.select(first.key());
        }
    }

    /// Find something in the background. It is shown unless the list has changed by then.
    fn load<R: Send + 'static>(
        &self,
        find: impl FnOnce() -> R + Send + 'static,
        show: impl FnOnce(&Self, R) + 'static,
    ) {
        let (menu, load) = (self.this.clone(), self.load.get());
        background(find, move |found| {
            if let Some(menu) = menu.upgrade().filter(|menu| menu.load.get() == load) {
                show(&menu, found);
            }
        });
    }

    // Available updates

    fn sources(&self) -> &[Source] {
        let all = &self.updates.sources;
        match self.view(Shown::Available).option.get() {
            0 => all,
            at => &all[at - 1..at],
        }
    }

    fn is_complete(&self) -> bool {
        let found = self.found.borrow();
        self.sources()
            .iter()
            .all(|source| found.contains_key(source))
    }

    fn show_available(&self) {
        if self.is_complete() {
            self.check_sources(); // at once, without a blank moment
            return;
        }
        self.say("Checking for updates…");
        let updates = self.updates.clone();
        self.load(
            move || updates.is_running(),
            |menu, running| {
                if !running {
                    menu.check_sources();
                    return;
                }
                menu.say("An update is running");
                menu.forget(); // it changes what is left to install
                let this = menu.this.clone();
                let again = after(RUNNING, move || {
                    if let Some(menu) = this.upgrade() {
                        menu.show(Shown::Available);
                    }
                });
                menu.waiting.replace(Some(again));
            },
        );
    }

    fn forget(&self) {
        self.found.take();
        self.asked.take();
        self.check.set(self.check.get().wrapping_add(1));
    }

    /// Show what is known. Every source is checked once, and the option only filters, as
    /// checking takes several seconds.
    fn check_sources(&self) {
        for source in self.sources() {
            self.add_found(*source);
        }
        self.show_progress();
        for &source in &self.updates.sources {
            if !self.asked.borrow_mut().insert(source) {
                continue;
            }
            let (updates, menu, check) =
                (self.updates.clone(), self.this.clone(), self.check.get());
            background(
                move || updates.available(source),
                move |packages| {
                    let menu = menu.upgrade().filter(|menu| menu.check.get() == check);
                    let Some(menu) = menu else { return };
                    menu.found.borrow_mut().insert(source, packages);
                    let is_shown = menu.shown.get() == Shown::Available;
                    if is_shown && menu.sources().contains(&source) {
                        menu.add_found(source);
                        menu.show_progress();
                    }
                },
            );
        }
    }

    fn add_found(&self, source: Source) {
        let packages = self.found.borrow().get(&source).cloned().flatten();
        self.add_packages(packages.unwrap_or_default());
    }

    fn show_progress(&self) {
        self.say_progress();
        self.show_action();
    }

    fn say_progress(&self) {
        let found = self.found.borrow();
        let names = |wanted: fn(Option<&Found>) -> bool| {
            let sources = self.sources().iter();
            let sources = sources.filter(|source| wanted(found.get(source)));
            let names: Vec<&str> = sources.map(|source| source.name()).collect();
            names.join(" and ")
        };
        let waiting = names(|found| found.is_none());
        let failed = names(|found| matches!(found, Some(None)));
        let others = self.others.get();
        let hints = [
            others.map(|name| format!("{name} updates automatically too")),
            self.updates.hint(SystemTime::now()),
        ];
        let with_hint = |text: &str| {
            let hints = hints.iter().flatten().map(String::as_str);
            let texts: Vec<&str> = [text].into_iter().chain(hints).collect();
            texts.join(". ")
        };
        self.say(&if !waiting.is_empty() {
            format!("Checking {waiting}…")
        } else if !failed.is_empty() {
            let missing = self.updates.missing(exists);
            let has_failed = |source| matches!(found.get(&source), Some(None));
            match missing.filter(|_| has_failed(Source::System)) {
                Some(package) => format!("Install {package} to check for updates"),
                None => with_hint(&format!("Couldn't check {failed}")),
            }
        } else if self.updates.sources.is_empty() {
            "No supported package manager".into()
        } else if self.listed.borrow().is_empty() {
            with_hint("Everything is up to date")
        } else {
            with_hint(if self.updates.updates_all() {
                "Unticked packages are held back, which can break others here in time"
            } else {
                "Unticked packages are held back until released"
            })
        });
    }

    // Packages

    fn load_held(&self) {
        let updates = self.updates.clone();
        self.load(
            move || updates.all_held(),
            |menu, held| {
                menu.say(if held.is_empty() {
                    "No held packages"
                } else {
                    "Tick the packages to release"
                });
                menu.add_packages(held);
            },
        );
    }

    fn is_releasing(&self) -> bool {
        self.shown.get() == Shown::Held
    }

    fn add_packages(&self, packages: Vec<Package>) {
        for package in packages {
            let line = Line::new(Orientation::Horizontal, 10);
            let (tick, note) = (Label::new(None), info_label(""));
            tick.add_css_class("up-tick");
            line.append(&tick);
            line.append(&text_label(&clean(&package.label)));
            line.append(&note);
            let (menu, at) = (self.this.clone(), self.listed.borrow().len());
            let uses = Uses {
                activate: Some(Box::new(move || {
                    if let Some(menu) = menu.upgrade() {
                        menu.toggle(at);
                    }
                })),
                ..Uses::default()
            };
            let key = format!("package-{}-{}", package.source.word(), package.key);
            self.list().add(&Row::custom(&key, None, line, uses));
            let listed = Listed {
                package,
                tick,
                note,
            };
            listed.show(self.is_releasing());
            self.listed.borrow_mut().push(listed);
        }
        self.show_action();
    }

    fn toggle(&self, at: usize) {
        if let Some(listed) = self.listed.borrow_mut().get_mut(at) {
            listed.package.ticked = !listed.package.ticked && !listed.package.fixed;
            listed.show(self.is_releasing());
        }
        self.show_action();
    }

    fn packages(&self) -> Vec<Package> {
        let listed = self.listed.borrow();
        listed.iter().map(|listed| listed.package.clone()).collect()
    }

    fn show_action(&self) {
        let text = action_text(&self.packages(), self.is_releasing());
        // With every update wanted in the list, so that none is missed.
        let is_ready = self.is_releasing() || self.is_complete();
        self.apply.set_enabled(text.is_some() && is_ready);
        self.apply_text
            .set_text(text.as_deref().unwrap_or("Nothing to do"));
        if self.context.is_open(Self::NAME) {
            self.context.rows_changed();
        }
    }

    fn apply(&self) {
        let steps = plan(&self.packages(), self.is_releasing());
        if !steps.is_empty() {
            let words = steps.iter().flat_map(|step| step.words());
            let words: Vec<&str> = ["update-install"].into_iter().chain(words).collect();
            self.leave_for(&words);
        }
    }

    // Past updates

    fn load_text(&self, select: bool, find: impl FnOnce() -> Past + Send + 'static) {
        self.say("Loading…");
        self.load(find, move |menu, (time, lines)| {
            let view = TextView::builder()
                .editable(false)
                .cursor_visible(false)
                .focusable(false)
                .can_target(false)
                .wrap_mode(WrapMode::WordChar)
                .hexpand(true)
                .build();
            view.add_css_class("up-text");
            let lines: Vec<String> = lines.iter().map(|line| clean(line)).collect();
            view.buffer().set_text(&lines.join("\n"));
            let line = Line::new(Orientation::Horizontal, 0);
            line.append(&view);
            let row = Row::custom(TEXT, None, line, Uses::default());
            row.widget().add_css_class("up-block");
            menu.list().add(&row);
            let time = time.map(|time| {
                let time = time.to_zoned_datetime(TimeZone::system());
                time.strftime("%A %-d %B, %H:%M").to_string()
            });
            menu.say(&time.unwrap_or_default());
            menu.context.rows_changed();
            if select {
                menu.context.select(TEXT);
            }
        });
    }
}
