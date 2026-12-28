//! The sound menu: output, microphone and each app's volume. It follows changes made
//! elsewhere while it is open.

mod runner;
mod volume;

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::rc::{Rc, Weak};
use std::time::Duration;

use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::gtk4::Label;
use deskd_ui::gtk4::pango::EllipsizeMode;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::jobs::{Newest, Timer, after};
use deskd_ui::list::{Group, Height, List};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;
use deskd_ui::{gio, glib};

use self::runner::Runner;
use self::volume::{SETTLE, VolumeRow};
use crate::sound::{self, Entry, Kind, Sound};

/// Three of them; more scroll.
const APPS_HEIGHT: f64 = 156.0;
/// Changes come in bursts.
const EVENT_DELAY: Duration = Duration::from_millis(40);

const SPEAKER: [&str; 2] = ["\u{f028}", "\u{f026}"];
const MICROPHONE: [&str; 2] = ["\u{f130}", "\u{f131}"];

pub struct SoundMenu {
    this: Weak<Self>,
    runner: Rc<Runner>,
    reader: Rc<Newest<(), Option<Sound>>>,
    sound: RefCell<Option<Sound>>,
    output: Rc<VolumeRow>,
    input: Rc<VolumeRow>,
    parts: RefCell<Option<Parts>>,
    apps: RefCell<Vec<Rc<VolumeRow>>>,
    back: Row,
    events: RefCell<Option<Events>>,
    refresh: RefCell<Option<Timer>>,
    is_open: Cell<bool>,
    context: Context,
}

/// What is built with the card.
struct Parts {
    outputs: Group,
    inputs: Group,
    apps: List,
    no_apps: Label,
}

impl Menu for SoundMenu {
    // The bar's and the old menus' name for it.
    const NAME: &'static str = "audio";
    const ALONG: Along = Along::End;
    const WIDTH: i32 = 460;
    const CSS: &'static str = include_str!("style.css");
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        let runner = Rc::new(Runner::default());
        Rc::new_cyclic(|this: &Weak<Self>| {
            let menu = this.clone();
            let reader = Newest::new(
                |()| sound::read().ok(),
                move |sound| {
                    if let Some(menu) = menu.upgrade() {
                        menu.show(sound);
                    }
                },
            );
            Self {
                this: this.clone(),
                output: VolumeRow::new("sink", SPEAKER, &runner),
                input: VolumeRow::new("source", MICROPHONE, &runner),
                runner,
                reader,
                sound: RefCell::default(),
                parts: RefCell::default(),
                apps: RefCell::default(),
                back: Row::back(),
                events: RefCell::default(),
                refresh: RefCell::default(),
                is_open: Cell::new(false),
                context: context.clone(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.title("Output");
        card.add(&self.output.row);
        let outputs = card.group();
        card.title("Microphone");
        card.add(&self.input.row);
        let inputs = card.group();
        card.title("Apps");
        let apps = card.list(Height::Fixed(APPS_HEIGHT));
        let no_apps = Label::builder()
            .label("Nothing playing")
            .xalign(0.0)
            .build();
        no_apps.add_css_class("au-empty");
        apps.content().append(&no_apps);
        card.add(&self.back);
        self.parts.replace(Some(Parts {
            outputs,
            inputs,
            apps,
            no_apps,
        }));
        self.show(None);
        // So that there is something to show when it opens for the first time.
        self.reader.start(());
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![self.output.row.clone()];
        if let Some(parts) = &*self.parts.borrow() {
            rows.extend(parts.outputs.rows());
            rows.push(self.input.row.clone());
            rows.extend(parts.inputs.rows());
            rows.extend(parts.apps.rows());
        }
        rows.retain(Row::is_enabled);
        rows.push(self.back.clone());
        rows
    }

    fn opened(&self) {
        self.is_open.set(true);
        if let Some(parts) = &*self.parts.borrow() {
            parts.apps.to_top();
        }
        self.reader.start(());
        let menu = self.this.clone();
        self.events.replace(Events::follow(move || {
            if let Some(menu) = menu.upgrade() {
                menu.refresh_soon(EVENT_DELAY);
            }
        }));
    }

    fn closed(&self) {
        self.is_open.set(false);
        self.events.take();
        self.refresh.take();
    }

    fn key(&self, row: Option<&Row>, key: Key) -> bool {
        if !matches!(key, Key::m | Key::M) {
            return false;
        }
        let apps = self.apps.borrow();
        let mut volumes = apps.iter().chain([&self.output, &self.input]);
        if let Some(volume) = volumes.find(|volume| Some(&volume.row) == row)
            && !self.context.is_repeat(key)
        {
            volume.toggle_mute();
        }
        true
    }
}

impl SoundMenu {
    /// Read everything again, unless that will happen anyway.
    fn refresh_soon(&self, time: Duration) {
        if self.refresh.borrow().is_some() {
            return;
        }
        let menu = self.this.clone();
        self.refresh.replace(Some(after(time, move || {
            if let Some(menu) = menu.upgrade() {
                menu.refresh.take();
                menu.reader.start(());
            }
        })));
    }

    /// None: the sound server didn't answer. What it said last stays then.
    fn show(&self, sound: Option<Sound>) {
        let Some(sound) = sound else {
            if self.sound.borrow().is_none() {
                self.output.show(None);
                self.input.show(None);
            }
            return;
        };
        if let Some(parts) = &*self.parts.borrow() {
            let find = |all: &[Entry], name: &Option<String>| {
                let mut all = all.iter();
                all.find(|entry| Some(&entry.target) == name.as_ref())
                    .cloned()
            };
            self.output.show(find(&sound.outputs, &sound.output));
            self.input.show(find(&sound.inputs, &sound.input));
            self.show_devices(&parts.outputs, &sound.outputs, sound.output.as_ref());
            self.show_devices(&parts.inputs, &sound.inputs, sound.input.as_ref());
            self.show_apps(parts, &sound.apps);
        }
        let is_first = self.sound.replace(Some(sound)).is_none();
        if !self.is_open.get() {
            return;
        }
        if is_first {
            self.context.select(self.output.row.key()); // only Back could be selected
        } else {
            self.context.rows_changed();
        }
        // A value that was skipped as it settled still has to show in the end.
        let apps = self.apps.borrow();
        let mut volumes = apps.iter().chain([&self.output, &self.input]);
        if volumes.any(|volume| volume.is_settling()) {
            self.refresh_soon(SETTLE);
        }
    }

    fn show_devices(&self, group: &Group, devices: &[Entry], used: Option<&String>) {
        // With one there is nothing to choose.
        let devices = if devices.len() > 1 { devices } else { &[] };
        let old = group.all_rows();
        let rows = devices.iter().map(|device| {
            let key = device.key();
            let row = old.iter().find(|row| row.key() == key).cloned();
            let row = row.unwrap_or_else(|| self.device_row(device));
            let is_used = Some(&device.target) == used;
            row.set_mark(if is_used { "✓" } else { "" });
            row
        });
        group.set_rows(rows.collect());
    }

    fn device_row(&self, device: &Entry) -> Row {
        let (menu, target) = (self.this.clone(), device.target.clone());
        let kind = device.kind;
        let row = Row::mark(&device.key(), &device.label, "", "", None, move || {
            let Some(menu) = menu.upgrade() else { return };
            let sound = menu.sound.borrow();
            let Some(sound) = &*sound else { return };
            let devices = match kind {
                Kind::Input => &sound.inputs,
                _ => &sound.outputs,
            };
            if let Some(device) = devices.iter().find(|device| device.target == target) {
                for command in sound.use_commands(device) {
                    menu.runner.run(command, None);
                }
            }
        });
        // Devices often share a long first part and differ at the end.
        let text = row
            .widget()
            .first_child()
            .and_then(|mark| mark.next_sibling());
        if let Some(text) = text.and_downcast::<Label>() {
            text.set_ellipsize(EllipsizeMode::Middle);
        }
        row
    }

    fn show_apps(&self, parts: &Parts, apps: &[Entry]) {
        let old = self.apps.take();
        let volumes: Vec<Rc<VolumeRow>> = apps
            .iter()
            .map(|app| {
                let key = app.key();
                let volume = old.iter().find(|volume| volume.row.key() == key);
                let volume = volume.cloned();
                let volume = volume.unwrap_or_else(|| VolumeRow::new(&key, SPEAKER, &self.runner));
                volume.show(Some(app.clone()));
                volume
            })
            .collect();
        let rows = volumes.iter().map(|volume| volume.row.clone());
        parts.apps.set_rows(rows.collect());
        parts.no_apps.set_visible(apps.is_empty());
        self.apps.replace(volumes);
    }
}

/// `pactl subscribe`, until this is dropped.
struct Events {
    program: gio::Subprocess,
    reader: glib::JoinHandle<()>,
}

impl Events {
    fn follow(changed: impl Fn() + 'static) -> Option<Self> {
        let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
        let words = ["env", "LC_ALL=C.UTF-8", "pactl", "subscribe"].map(OsStr::new);
        let program = gio::Subprocess::newv(&words, flags).ok()?;
        let lines = gio::DataInputStream::new(&program.stdout_pipe()?);
        let reader = glib::spawn_future_local(async move {
            while let Ok(Some(line)) = lines.read_line_future(glib::Priority::DEFAULT).await {
                if sound::is_change(&String::from_utf8_lossy(&line)) {
                    changed();
                }
            }
        });
        Some(Self { program, reader })
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        self.reader.abort();
        self.program.force_exit();
    }
}
