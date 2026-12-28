//! The row with a volume.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use deskd_ui::glib;
use deskd_ui::gtk4::pango::EllipsizeMode;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::gtk4::{Box, Button, Label, Orientation, Scale};
use deskd_ui::rows::{Row, Uses, set_class, text_label};

use super::runner::Runner;
use crate::sound::Entry;

/// After a change here, older values still arrive for this long.
pub const SETTLE: Duration = Duration::from_millis(600);
const STEP: i32 = 5;

/// A mute button, a slider and the percentage of a device or an app.
pub struct VolumeRow {
    pub row: Row,
    name: Label,
    mute: Button,
    scale: Scale,
    percent: Label,
    /// The symbols for on and muted.
    symbols: [&'static str; 2],
    entry: RefCell<Option<Entry>>,
    changed: Cell<Option<Instant>>,
    runner: Rc<Runner>,
}

impl VolumeRow {
    pub fn new(key: &str, symbols: [&'static str; 2], runner: &Rc<Runner>) -> Rc<Self> {
        let widget = Box::new(Orientation::Vertical, 0);
        let name = text_label("");
        name.add_css_class("au-name");
        // Devices often share a long first part and differ at the end.
        name.set_ellipsize(EllipsizeMode::Middle);
        let line = Box::new(Orientation::Horizontal, 10);
        let mute = Button::builder().focusable(false).build();
        mute.add_css_class("au-mute");
        let scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
        scale.set_draw_value(false);
        scale.set_focusable(false);
        scale.set_hexpand(true);
        let percent = Label::builder().xalign(1.0).width_chars(5).build();
        percent.add_css_class("au-percent");
        line.append(&mute);
        line.append(&scale);
        line.append(&percent);
        widget.append(&name);
        widget.append(&line);

        Rc::new_cyclic(|this: &Weak<Self>| {
            let menu = this.clone();
            mute.connect_clicked(move |_| {
                if let Some(this) = menu.upgrade() {
                    this.toggle_mute();
                }
            });
            let menu = this.clone();
            scale.connect_change_value(move |_, _, value| {
                if let Some(this) = menu.upgrade() {
                    this.set_volume(value.round() as i32);
                }
                glib::Propagation::Stop // set_volume moves the slider
            });
            let (mutes, adjusts) = (this.clone(), this.clone());
            let uses = Uses {
                activate: Some(std::boxed::Box::new(move || {
                    if let Some(this) = mutes.upgrade() {
                        this.toggle_mute();
                    }
                })),
                adjust: Some(std::boxed::Box::new(move |by| {
                    if let Some(this) = adjusts.upgrade() {
                        this.step(by);
                    }
                })),
                has_buttons: true,
            };
            Self {
                row: Row::custom(key, None, widget, uses),
                name,
                mute,
                scale,
                percent,
                symbols,
                entry: RefCell::default(),
                changed: Cell::default(),
                runner: runner.clone(),
            }
        })
    }

    pub fn is_settling(&self) -> bool {
        self.changed.get().is_some_and(|at| at.elapsed() < SETTLE)
    }

    /// Show a reading, or that there is nothing.
    pub fn show(&self, new: Option<Entry>) {
        let label = new.as_ref().map_or("Not available", |new| &new.label);
        self.name.set_text(label);
        self.row.set_enabled(new.is_some());
        let target = |entry: &Option<Entry>| entry.as_ref().map(|entry| entry.target.clone());
        let is_same = target(&new).is_some() && target(&new) == target(&self.entry.borrow());
        if !(is_same && self.is_settling()) {
            self.entry.replace(new);
            self.update();
        }
    }

    fn update(&self) {
        let entry = self.entry.borrow();
        let volume = entry.as_ref().map_or(0, |entry| entry.volume);
        let muted = entry.as_ref().is_some_and(|entry| entry.muted);
        self.scale.set_value(volume.into());
        self.percent.set_text(&format!("{volume}%"));
        self.mute.set_label(self.symbols[usize::from(muted)]);
        set_class(self.row.widget(), "muted", muted);
    }

    fn step(&self, by: i32) {
        let volume = self.entry.borrow().as_ref().map(|entry| entry.volume);
        if let Some(volume) = volume {
            self.set_volume(volume.cast_signed() + by * STEP);
        }
    }

    fn set_volume(&self, percent: i32) {
        self.change(true, |entry| {
            // Other programs can go above 100%. That may stay, but not get louder here.
            entry.volume = percent.max(0).cast_unsigned().min(entry.volume.max(100));
            entry.volume_command()
        });
    }

    pub fn toggle_mute(&self) {
        self.change(false, |entry| {
            entry.muted = !entry.muted;
            entry.mute_command()
        });
    }

    /// Change the entry here at once, and with the command that this returns.
    fn change(&self, replaces: bool, change: impl Fn(&mut Entry) -> Vec<String>) {
        let command = self.entry.borrow_mut().as_mut().map(change);
        let Some(command) = command else { return };
        self.changed.set(Some(Instant::now()));
        self.runner.run(command, replaces.then(|| self.row.key()));
        self.update();
    }
}
