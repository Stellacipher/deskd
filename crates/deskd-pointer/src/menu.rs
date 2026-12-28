//! The Mouse & trackpad menu. Changes apply at once.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use deskd_ui::edge::Along;
use deskd_ui::glib;
use deskd_ui::menu::{Card, Context, Menu, Status};
use deskd_ui::rows::{NumberSpec, Row};

use crate::settings::{HIGHEST, LOWEST, PointerConfig, Speed, Store};

/// Holding a key changes a value faster than Hyprland can apply it.
const APPLY_AFTER: Duration = Duration::from_millis(120);

pub struct PointerMenu {
    context: Context,
    store: Store,
    /// The settings in use.
    saved: RefCell<PointerConfig>,
    /// The settings shown, which get applied and saved when the timer ends.
    wanted: RefCell<PointerConfig>,
    timer: RefCell<Option<glib::SourceId>>,
    trackpads: RefCell<Vec<String>>,
    has_trackpad: Cell<bool>,
    is_open: Cell<bool>,

    mouse_sensitivity: Row,
    mouse_scroll: Row,
    trackpad_sensitivity: Row,
    trackpad_scroll: Row,
    natural_scroll: Row,
    tap_to_click: Row,
    reset: Row,
    back: Row,
    trackpad: RefCell<Option<Card>>,
    status: RefCell<Option<Status>>,
}

type Pick<T> = fn(&mut PointerConfig) -> &mut T;

fn speed_row(menu: &Weak<PointerMenu>, key: &str, text: &str, pick: Pick<Speed>) -> Row {
    let spec = NumberSpec {
        lowest: LOWEST,
        highest: HIGHEST,
        step: |value, by| Speed::try_from(value).map_or(value, |speed| speed.step(by).get()),
        parse: |text| Speed::parse(text).map(Speed::get),
        show: |value| format!("{value:?}"), // 1.0, not 1
    };
    let menu = menu.clone();
    Row::number(key, text, spec, move |value| {
        if let (Some(menu), Ok(speed)) = (menu.upgrade(), Speed::try_from(value)) {
            menu.change(|config| *pick(config) = speed);
        }
    })
}

fn switch_row(menu: &Weak<PointerMenu>, key: &str, text: &str, pick: Pick<bool>) -> Row {
    let menu = menu.clone();
    Row::toggle(key, text, move |on| {
        if let Some(menu) = menu.upgrade() {
            menu.change(|config| *pick(config) = on);
        }
    })
}

impl Menu for PointerMenu {
    const NAME: &'static str = "pointer";
    const ALONG: Along = Along::Center;
    const WIDTH: i32 = 460;
    type Config = PointerConfig;

    fn new(context: &Context, config: PointerConfig) -> Rc<Self> {
        let store = Store::new(context.paths.clone(), context.hypr.clone());
        // With a mistake in the TOML, what Hyprland has is the last good state.
        let mistaken = store.load().is_err();
        let config = if mistaken {
            store.last_applied().unwrap_or(config)
        } else {
            config
        };
        let menu = Rc::new_cyclic(|menu: &Weak<Self>| {
            let resetting = menu.clone();
            let reset = move || {
                if let Some(menu) = resetting.upgrade() {
                    menu.change(|config| *config = PointerConfig::default());
                    menu.apply();
                }
            };
            Self {
                context: context.clone(),
                store,
                saved: RefCell::new(config.clone()),
                wanted: RefCell::new(config),
                timer: RefCell::default(),
                trackpads: RefCell::default(),
                has_trackpad: Cell::new(false),
                is_open: Cell::new(false),
                mouse_sensitivity: speed_row(menu, "mouse_sensitivity", "Sensitivity", |c| {
                    &mut c.mouse.sensitivity
                }),
                mouse_scroll: speed_row(menu, "mouse_scroll", "Scroll speed", |c| {
                    &mut c.mouse.scroll
                }),
                trackpad_sensitivity: speed_row(menu, "trackpad_sensitivity", "Sensitivity", |c| {
                    &mut c.trackpad.sensitivity
                }),
                trackpad_scroll: speed_row(menu, "trackpad_scroll", "Scroll speed", |c| {
                    &mut c.trackpad.scroll
                }),
                natural_scroll: switch_row(menu, "natural_scroll", "Natural scroll", |c| {
                    &mut c.trackpad.natural_scroll
                }),
                tap_to_click: switch_row(menu, "tap_to_click", "Tap to click", |c| {
                    &mut c.trackpad.tap_to_click
                }),
                reset: Row::action(
                    "reset",
                    "Reset to defaults",
                    Some('r'),
                    Some("Reset all of these?"),
                    reset,
                ),
                back: Row::back(),
                trackpad: RefCell::default(),
                status: RefCell::default(),
            }
        });
        menu.find_trackpads();
        if !mistaken {
            let synced = menu
                .store
                .sync(&menu.saved.borrow(), &menu.trackpads.borrow());
            if let Err(problem) = synced {
                menu.report_refused_file(&problem);
            }
        }
        menu
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.title("Mouse");
        card.add(&self.mouse_sensitivity);
        card.add(&self.mouse_scroll);
        let trackpad = card.section();
        trackpad.title("Trackpad");
        trackpad.add(&self.trackpad_sensitivity);
        trackpad.add(&self.trackpad_scroll);
        trackpad.add(&self.natural_scroll);
        trackpad.add(&self.tap_to_click);
        self.trackpad.replace(Some(trackpad));
        self.status.replace(Some(card.status()));
        card.add(&self.reset);
        card.add(&self.back);
        self.show_values();
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![&self.mouse_sensitivity, &self.mouse_scroll];
        if self.has_trackpad.get() {
            rows.extend([
                &self.trackpad_sensitivity,
                &self.trackpad_scroll,
                &self.natural_scroll,
                &self.tap_to_click,
            ]);
        }
        if self.reset.is_enabled() {
            rows.push(&self.reset);
        }
        rows.push(&self.back);
        rows.into_iter().cloned().collect()
    }

    fn opened(&self) {
        self.is_open.set(true);
        self.find_trackpads();
        self.show_values();
    }

    fn closed(&self) {
        self.is_open.set(false);
        self.apply();
    }

    fn config_changed(&self, config: PointerConfig) {
        if config == *self.saved.borrow() {
            return; // saved from here
        }
        self.stop_timer();
        match self.store.apply(&config, &self.trackpads.borrow()) {
            Ok(()) => {
                self.saved.replace(config);
            }
            Err(problem) => self.report_refused_file(&problem),
        }
        self.wanted.replace(self.saved.borrow().clone());
        self.show_values();
    }
}

impl PointerMenu {
    fn find_trackpads(&self) {
        let connected = self.store.connected_trackpads();
        self.has_trackpad.set(!connected.is_empty());
        // Unplugged trackpads stay, so they still have their speed when they return.
        let mut trackpads = self.store.known_trackpads();
        trackpads.extend(connected);
        let mut seen = Vec::new();
        trackpads.retain(|name| {
            let is_new = !seen.contains(name);
            seen.push(name.clone());
            is_new
        });
        self.trackpads.replace(trackpads);
    }

    fn show_values(&self) {
        let config = self.wanted.borrow();
        self.mouse_sensitivity
            .set_number(config.mouse.sensitivity.get());
        self.mouse_scroll.set_number(config.mouse.scroll.get());
        self.trackpad_sensitivity
            .set_number(config.trackpad.sensitivity.get());
        self.trackpad_scroll
            .set_number(config.trackpad.scroll.get());
        self.natural_scroll.set_on(config.trackpad.natural_scroll);
        self.tap_to_click.set_on(config.trackpad.tap_to_click);
        self.reset.set_enabled(*config != PointerConfig::default());
        if let Some(trackpad) = &*self.trackpad.borrow() {
            trackpad.set_visible(self.has_trackpad.get());
        }
    }

    fn set_status(&self, text: &str) {
        if let Some(status) = &*self.status.borrow() {
            status.set(text);
        }
    }

    fn change(self: &Rc<Self>, change: impl FnOnce(&mut PointerConfig)) {
        self.set_status("");
        change(&mut self.wanted.borrow_mut());
        self.show_values();
        if self.timer.borrow().is_none() {
            let menu = Rc::downgrade(self);
            let timer = glib::timeout_add_local_once(APPLY_AFTER, move || {
                if let Some(menu) = menu.upgrade() {
                    menu.timer.take(); // it has run, so it can't be removed any more
                    menu.save();
                }
            });
            self.timer.replace(Some(timer));
        }
    }

    fn stop_timer(&self) -> bool {
        self.timer.take().map(glib::SourceId::remove).is_some()
    }

    /// Save a change that still waits for the timer.
    fn apply(&self) {
        if self.stop_timer() {
            self.save();
        }
    }

    fn save(&self) {
        let wanted = self.wanted.borrow().clone();
        if wanted == *self.saved.borrow() {
            return;
        }
        let saved = self
            .store
            .save(&self.saved.borrow(), &wanted, &self.trackpads.borrow());
        match saved {
            Ok(()) => {
                self.saved.replace(wanted);
            }
            Err(problem) => {
                self.wanted.replace(self.saved.borrow().clone());
                self.show_values();
                if self.is_open.get() {
                    self.set_status(&problem);
                } else {
                    self.context.notify("Mouse & trackpad", &problem);
                }
            }
        }
    }

    fn report_refused_file(&self, problem: &str) {
        self.context
            .notify("Settings not used", &format!("pointer.toml: {problem}"));
    }
}
