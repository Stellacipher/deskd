//! The Bluetooth menu.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use deskd_core::text::clean;
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::glib;
use deskd_ui::glib::variant::{ToVariant, Variant};
use deskd_ui::items::{Detail, Item, Items, Owner};
use deskd_ui::jobs::{Timer, after, every};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::Row;

use crate::agent::{Agent, Call, Event, Question};
use crate::bluez::{self, Adapter, Device, State, reason};

const REFRESH: Duration = Duration::from_secs(1);
const SCAN_TIME: Duration = Duration::from_secs(20);

pub struct BluetoothMenu {
    this: Weak<Self>,
    context: Context,
    state: RefCell<State>,
    /// Whether it is being read, and has to be read once more after that.
    reading: Cell<bool>,
    again: Cell<bool>,
    /// How many things are being done, which go on if the menu is closed.
    busy: Cell<u32>,
    /// Whether BlueZ still has to answer the call to scan.
    starting: Cell<bool>,
    refreshes: RefCell<Option<Timer>>,
    /// Ends the scan that is running.
    scan: RefCell<Option<Timer>>,
    agent: RefCell<Option<Agent>>,
    /// Whether BlueZ is being told about the agent.
    registering: Cell<bool>,
    question: RefCell<Option<Asked>>,
    /// The device being paired from here, and whether that was canceled.
    pairing: RefCell<Option<String>>,
    canceled: Cell<bool>,
    power: Row,
    visible: Row,
    scan_row: Row,
    items: OnceCell<Rc<Items>>,
}

struct Asked {
    device: String,
    question: Question,
    /// None: BlueZ doesn't wait for an answer.
    call: Option<Call>,
}

impl Menu for BluetoothMenu {
    const NAME: &'static str = "bluetooth";
    const ALONG: Along = Along::End;
    const WIDTH: i32 = 460;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let toggle = |key, text, set: fn(&Self, bool)| {
                let menu = this.clone();
                Row::toggle(key, text, move |on| {
                    if let Some(menu) = menu.upgrade() {
                        set(&menu, on);
                    }
                })
            };
            let scan = this.clone();
            Self {
                this: this.clone(),
                context: context.clone(),
                state: RefCell::default(),
                reading: Cell::default(),
                again: Cell::default(),
                busy: Cell::default(),
                starting: Cell::default(),
                refreshes: RefCell::default(),
                scan: RefCell::default(),
                agent: RefCell::default(),
                registering: Cell::default(),
                question: RefCell::default(),
                pairing: RefCell::default(),
                canceled: Cell::default(),
                power: toggle("power", "Bluetooth", |menu, on| {
                    menu.change(async move |adapter| adapter.turn(on).await);
                }),
                visible: toggle("visible", "Visible to other devices", |menu, on| {
                    menu.change(async move |adapter| adapter.show(on).await);
                }),
                scan_row: Row::action("scan", "Scan for devices", None, None, move || {
                    if let Some(menu) = scan.upgrade() {
                        menu.scan();
                    }
                }),
                items: OnceCell::new(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.add(&self.power);
        card.add(&self.visible);
        card.title("Devices");
        card.add(&self.scan_row);
        let this: Weak<Self> = Rc::downgrade(self);
        let items = Items::new(card, &self.context, Self::NAME, "Bluetooth", 300.0, this);
        let _ = self.items.set(items);
    }

    fn rows(&self) -> Vec<Row> {
        let top = [&self.power, &self.visible, &self.scan_row];
        let mut rows: Vec<Row> = top.into_iter().cloned().collect();
        rows.extend(self.items().rows());
        rows.retain(Row::is_enabled);
        rows
    }

    fn opened(&self) {
        self.items().reset();
        self.state.take();
        self.show();
        self.items().say("");
        self.refresh();
        let menu = self.this.clone();
        self.refreshes.replace(Some(every(REFRESH, move || {
            if let Some(menu) = menu.upgrade() {
                menu.refresh();
            }
        })));
    }

    fn closed(&self) {
        self.refreshes.take();
        self.stop_scan();
        self.cancel();
        self.leave();
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        self.items().key(key)
    }
}

impl Owner for BluetoothMenu {
    fn details(&self, path: &str) -> Vec<Detail> {
        let Some(device) = self.state.borrow().device(path).cloned() else {
            return Vec::new();
        };
        let row = |id: &str, text: &str, confirm: Option<&str>, act: fn(&Self, Device)| {
            let (menu, device) = (self.this.clone(), device.clone());
            let id = format!("{path}/{id}");
            Detail::from(Row::action(&id, text, None, confirm, move || {
                if let Some(menu) = menu.upgrade() {
                    act(&menu, device.clone());
                }
            }))
        };
        let first = if device.is_connected {
            row("disconnect", "Disconnect", None, Self::disconnect)
        } else if device.is_paired {
            row("connect", "Connect", None, Self::connect)
        } else {
            row("connect", "Pair and connect", None, Self::connect)
        };
        let trust = if device.is_trusted {
            "Ask before it connects"
        } else {
            "Let it connect by itself"
        };
        let question = format!("Remove {}?", device.name);
        vec![
            first,
            row("rename", "Rename", None, Self::ask_name),
            row("trust", trust, None, |menu, device| {
                let is_trusted = device.is_trusted;
                menu.change(async move |_| bluez::trust(&device.path, !is_trusted).await);
            }),
            row("remove", "Remove", Some(&question), Self::remove),
        ]
    }

    fn cancelled(&self) {
        self.cancel();
        self.items().close();
    }
}

impl BluetoothMenu {
    fn items(&self) -> &Items {
        self.items.get().expect("the menu is built")
    }

    fn is_open(&self) -> bool {
        self.context.is_open(Self::NAME)
    }

    fn adapter(&self) -> Option<Adapter> {
        self.state.borrow().adapter.clone()
    }

    // Reading

    fn refresh(&self) {
        if self.reading.get() {
            self.again.set(true);
        } else if let Some(menu) = self.this.upgrade() {
            glib::spawn_future_local(async move { menu.read().await });
        }
    }

    async fn read(&self) {
        self.reading.set(true);
        loop {
            self.again.set(false);
            let state = State::read().await;
            if !self.is_open() {
                break;
            }
            if !state.is_running {
                self.agent.take();
            }
            let has_adapter = state.adapter.is_some();
            let old = self.state.replace(state);
            let is_new = has_adapter && old.adapter.is_none();
            if is_new && self.busy.get() == 0 {
                self.items().say(""); // it said that there is none
            }
            self.show();
            if is_new {
                self.context.select("power"); // until now there was only Back
            }
            self.register();
            if !self.again.get() {
                break;
            }
        }
        self.reading.set(false);
    }

    fn show(&self) {
        let state = self.state.borrow().clone();
        let adapter = state.adapter.as_ref();
        let is_on = adapter.is_some_and(|adapter| adapter.is_on);
        self.power.set_on(is_on);
        self.power.set_enabled(adapter.is_some());
        let is_visible = adapter.is_some_and(|adapter| adapter.is_visible);
        self.visible.set_on(is_on && is_visible);
        self.visible.set_enabled(is_on);
        self.scan_row.set_enabled(is_on);
        self.show_scan();
        if !is_on {
            self.items().clear();
            if adapter.is_none() && self.busy.get() == 0 {
                self.items().say(if state.is_running {
                    "No Bluetooth adapter found"
                } else {
                    "The Bluetooth service isn't running"
                });
            }
            self.context.rows_changed();
            return;
        }
        let opened = self.items().opened();
        let mut items: Vec<(u8, Item)> = Vec::new();
        for device in &state.devices {
            let (rank, mark) = match (device.is_connected, device.is_paired) {
                (true, _) => (0, "✓"),
                (false, true) => (1, "•"),
                (false, false) => (2, ""),
            };
            if rank == 2 && !device.has_name && opened.as_ref() != Some(&device.path) {
                continue;
            }
            let battery = device.battery.map(|percent| format!("{percent}%"));
            let item = Item {
                key: device.path.clone(),
                name: device.name.clone(),
                mark: mark.into(),
                info: battery.unwrap_or_default(),
            };
            items.push((rank, item));
        }
        items.sort_by_cached_key(|(rank, item)| (*rank, item.name.to_lowercase()));
        self.items()
            .set(items.into_iter().map(|(_, item)| item).collect());
    }

    // Doing something

    /// Say what is being done, do it, and tell how it ended.
    fn run(&self, text: &str, work: impl AsyncFnOnce(&Self) -> String + 'static) {
        let Some(menu) = self.this.upgrade() else {
            return;
        };
        self.busy.set(self.busy.get() + 1);
        self.items().close();
        self.items().say(text);
        glib::spawn_future_local(async move {
            let end = work(&menu).await;
            if menu.is_open() {
                menu.read().await; // so that what it shows fits what it says
            }
            menu.busy.set(menu.busy.get() - 1);
            menu.items().report(&end);
            if !menu.is_open() {
                menu.leave();
            }
        });
    }

    /// Change a setting. Says something only if that fails.
    fn change(&self, set: impl AsyncFnOnce(Adapter) -> Result<(), glib::Error> + 'static) {
        let (Some(adapter), Some(menu)) = (self.adapter(), self.this.upgrade()) else {
            return;
        };
        glib::spawn_future_local(async move {
            if let Err(error) = set(adapter).await {
                let text = format!("Couldn't change that: {}", reason(&error));
                menu.items().report(&text);
            }
            if menu.is_open() {
                menu.refresh();
            }
        });
    }

    fn ask_name(&self, device: Device) {
        let (menu, path) = (self.this.clone(), device.path.clone());
        let id = format!("{path}/name");
        let entry = Row::entry(&id, "New name", &device.name, false, move |text| {
            let Some(menu) = menu.upgrade() else { return };
            let name = text.trim().to_owned();
            if !name.is_empty() {
                menu.items().close();
                let path = path.clone();
                menu.change(async move |_| bluez::rename(&path, &name).await);
            }
        });
        self.items().ask(&device.path, vec![entry.into()], true);
    }

    fn disconnect(&self, Device { path, name, .. }: Device) {
        self.run(
            &format!("Disconnecting {name}…"),
            async move |_| match bluez::disconnect(&path).await {
                Ok(()) => format!("Disconnected {name}"),
                Err(error) => format!("Couldn't disconnect {name}: {}", reason(&error)),
            },
        );
    }

    fn remove(&self, Device { path, name, .. }: Device) {
        let Some(adapter) = self.adapter() else {
            return;
        };
        self.run(
            &format!("Removing {name}…"),
            async move |menu| match adapter.remove(&path).await {
                Ok(()) => {
                    menu.items().remove(&path);
                    format!("Removed {name}")
                }
                Err(error) => format!("Couldn't remove {name}: {}", reason(&error)),
            },
        );
    }

    /// Connect a device, pairing it first if needed.
    fn connect(&self, device: Device) {
        let Device { path, name, .. } = device;
        if self.pairing.borrow().is_some() && !device.is_paired {
            self.items().say("Another device is still pairing");
            return;
        }
        let connecting = format!("Connecting to {name}…");
        if device.is_paired {
            self.run(&connecting, async move |_| finish(&path, &name).await);
            return;
        }
        self.pairing.replace(Some(path.clone()));
        self.canceled.set(false);
        self.run(&format!("Pairing {name}…"), async move |menu| {
            let paired = bluez::pair(&path).await;
            menu.pairing.take();
            menu.end_question();
            if let Err(error) = paired {
                if menu.canceled.get() {
                    return format!("Canceled pairing {name}");
                }
                let state = State::read().await;
                if !state.device(&path).is_some_and(|device| device.is_paired) {
                    return format!("Couldn't pair {name}: {}", reason(&error));
                }
            }
            menu.items().say(&connecting);
            let _ = bluez::trust(&path, true).await;
            finish(&path, &name).await
        });
    }

    fn scan(&self) {
        let Some(adapter) = self.adapter().filter(|_| self.scan.borrow().is_none()) else {
            return;
        };
        let (menu, failed) = (self.this.clone(), self.this.clone());
        self.scan.replace(Some(after(SCAN_TIME, move || {
            if let Some(menu) = menu.upgrade() {
                menu.stop_scan();
            }
        })));
        self.show_scan();
        self.starting.set(true);
        glib::spawn_future_local(async move {
            let started = adapter.scan().await;
            let Some(menu) = failed.upgrade() else { return };
            menu.starting.set(false);
            if started.is_ok() && menu.scan.borrow().is_none() {
                let _ = adapter.stop_scan().await; // it was to stop meanwhile
            }
            if let Err(error) = started {
                menu.scan.take();
                menu.show_scan();
                if menu.is_open() {
                    let text = format!("Couldn't scan: {}", reason(&error));
                    menu.items().say(&text);
                }
            }
        });
    }

    fn stop_scan(&self) {
        let Some(timer) = self.scan.take() else {
            return;
        };
        self.show_scan();
        // BlueZ refuses to stop while it starts, so that waits for `scan`.
        if let Some(adapter) = self.adapter().filter(|_| !self.starting.get()) {
            glib::spawn_future_local(async move {
                let _ = adapter.stop_scan().await;
            });
        }
        drop(timer); // last, as it may be what called this
    }

    fn show_scan(&self) {
        let is_scanning = self.scan.borrow().is_some();
        self.scan_row.set_text(if is_scanning {
            "Scanning…"
        } else {
            "Scan for devices"
        });
    }

    // BlueZ's questions

    /// Take BlueZ's questions while the menu is open.
    fn register(&self) {
        let has_adapter = self.state.borrow().adapter.is_some();
        if !has_adapter || self.agent.borrow().is_some() || self.registering.replace(true) {
            return;
        }
        let (menu, this) = (self.this.clone(), self.this.clone());
        glib::spawn_future_local(async move {
            let agent = Agent::new(move |event| {
                if let Some(menu) = this.upgrade() {
                    menu.handle(event);
                }
            });
            let agent = agent.await;
            let Some(menu) = menu.upgrade() else { return };
            menu.registering.set(false);
            menu.agent.replace(agent.ok());
            menu.leave();
        });
    }

    /// Stop taking questions, if the menu is closed and nothing goes on.
    fn leave(&self) {
        if !self.is_open() && self.busy.get() == 0 {
            self.agent.take();
        }
    }

    fn handle(&self, event: Event) {
        let (device, question, call) = match event {
            Event::Asked(device, question, call) => (device, question, call),
            Event::Ended => return self.end_question(),
            Event::Released => {
                self.end_question();
                self.agent.take();
                return;
            }
        };
        if !self.is_open() {
            return; // which refuses it
        }
        let is_ours = self.pairing.borrow().as_ref() == Some(&device);
        if is_ours && question == Question::Pair {
            call.answer(None); // that was asked for by pairing from here
            return;
        }
        let call = if let Question::Show(_) = question {
            call.answer(None);
            // It comes again for each digit typed on the device.
            let shown = self.question.borrow();
            if shown
                .as_ref()
                .is_some_and(|shown| shown.device == device && shown.question == question)
            {
                return;
            }
            None
        } else {
            Some(call)
        };
        self.end_question();
        let name = self.state.borrow().name(&device);
        let text = match &question {
            Question::Show(code) => format!("Type {} on {name}", clean(code)),
            Question::Code | Question::Number => format!("Enter the code for {name}"),
            Question::Same(number) => format!("Does {name} show {number:06}?"),
            Question::Pair => format!("Pair with {name}?"),
            Question::Connect => format!("Let {name} connect?"),
        };
        let mut details = vec![Detail::question(&text)];
        details.extend(self.answers(&device, &question));
        self.question.replace(Some(Asked {
            device: device.clone(),
            question,
            call,
        }));
        self.items().keep(&Item {
            key: device.clone(),
            name,
            mark: String::new(),
            info: String::new(),
        });
        // When the other device started this, leave the selection alone, so that an Enter
        // meant for something else can't accept it.
        self.items().ask(&device, details, is_ours);
    }

    fn answers(&self, device: &str, question: &Question) -> Vec<Detail> {
        let menu = self.this.clone();
        let is_number = match question {
            Question::Show(_) => return Vec::new(),
            Question::Code => false,
            Question::Number => true,
            _ => {
                let row = |id: &str, text: &str, act: fn(&Self)| {
                    let menu = menu.clone();
                    let id = format!("{device}/{id}");
                    Detail::from(Row::action(&id, text, None, None, move || {
                        if let Some(menu) = menu.upgrade() {
                            act(&menu);
                        }
                    }))
                };
                return vec![
                    row("yes", "Yes", |menu| menu.answer(None)),
                    row("no", "No", |menu| {
                        menu.cancel();
                        menu.items().close();
                    }),
                ];
            }
        };
        let id = format!("{device}/code");
        let entry = Row::entry(&id, "Code", "", false, move |text| {
            let Some(menu) = menu.upgrade() else { return };
            match code(text, is_number) {
                Ok(code) => menu.answer(Some(&code)),
                Err(problem) => menu.items().say(problem),
            }
        });
        vec![entry.into()]
    }

    fn answer(&self, value: Option<&Variant>) {
        let asked = self.question.take();
        self.items().close();
        if let Some(call) = asked.and_then(|asked| asked.call) {
            call.answer(value);
        }
    }

    /// Drop the question, refusing it if BlueZ still waits for an answer.
    fn end_question(&self) {
        if let Some(asked) = self.question.take()
            && self.items().opened() == Some(asked.device)
        {
            self.items().close();
        }
    }

    /// The question was turned down, which also ends pairing from here.
    fn cancel(&self) {
        let asked = self.question.borrow().as_ref().map(|q| q.device.clone());
        let pairing = self.pairing.borrow().clone();
        if let Some(device) = asked.filter(|asked| pairing.as_ref() == Some(asked)) {
            self.canceled.set(true);
            glib::spawn_future_local(async move {
                let _ = bluez::cancel_pairing(&device).await;
            });
        }
        self.end_question();
    }
}

/// Connect a paired device, and tell how that ended.
async fn finish(path: &str, name: &str) -> String {
    if let Err(error) = bluez::connect(path).await {
        // BlueZ can report an error after the device has connected.
        let state = State::read().await;
        if !state.device(path).is_some_and(|device| device.is_connected) {
            return format!("Couldn't connect to {name}: {}", reason(&error));
        }
    }
    format!("Connected to {name}")
}

/// A typed code as BlueZ wants it, or what is wrong with it.
fn code(text: &str, is_number: bool) -> Result<Variant, &'static str> {
    let text = text.trim();
    if !is_number {
        let fits = (1..=16).contains(&text.len());
        return fits
            .then(|| (text,).to_variant())
            .ok_or("The code has 1 to 16 characters");
    }
    let is_code = text.len() <= 6 && text.bytes().all(|byte| byte.is_ascii_digit());
    let number: Option<u32> = text.parse().ok().filter(|_| is_code);
    number
        .map(|number| (number,).to_variant())
        .ok_or("The code has up to 6 digits")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        assert_eq!(code(" 001234 ", true), Ok((1234_u32,).to_variant()));
        for bad in ["", "1234567", "12a", "+12", "١٢"] {
            assert!(code(bad, true).is_err(), "{bad}");
        }
        assert_eq!(code("0000", false), Ok(("0000",).to_variant()));
        assert!(code(" ", false).is_err() && code(&"x".repeat(17), false).is_err());
    }
}
