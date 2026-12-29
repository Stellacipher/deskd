//! The Wi-Fi menu.

use std::cell::{Cell, OnceCell, RefCell};
use std::fs;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use deskd_core::text::clean;
use deskd_ui::dbus::reason;
use deskd_ui::edge::Along;
use deskd_ui::gdk::Key;
use deskd_ui::glib;
use deskd_ui::gtk4::Label;
use deskd_ui::gtk4::prelude::*;
use deskd_ui::items::{Detail, Item, Items, Owner};
use deskd_ui::jobs::{Timer, every};
use deskd_ui::menu::{Card, Context, Menu, NoSettings};
use deskd_ui::rows::{Row, text_label};

use crate::manager::{Device, Manager, State};
use crate::network::{Band, Network, Security, channel, is_password, rate, signal_icon};

const REFRESH: Duration = Duration::from_secs(1);
const SCAN_TIME: Duration = Duration::from_secs(12);

pub struct WifiMenu {
    this: Weak<Self>,
    context: Context,
    manager: Manager,
    state: RefCell<State>,
    /// Whether it is being read, and has to be read once more after that.
    reading: Cell<bool>,
    again: Cell<bool>,
    /// How many things are being done, which go on if the menu is closed.
    busy: Cell<u32>,
    /// The time of the scan before this one, and when this one started.
    scan: Cell<Option<(i64, Instant)>>,
    /// The bytes received and sent, and when.
    traffic: Cell<Option<(Instant, u64, u64)>>,
    refreshes: RefCell<Option<Timer>>,
    power: Row,
    link: Label,
    address: Label,
    speed: Label,
    rescan: Row,
    items: OnceCell<Rc<Items>>,
}

impl Menu for WifiMenu {
    const NAME: &'static str = "wifi";
    const ALONG: Along = Along::End;
    const WIDTH: i32 = 460;
    type Config = NoSettings;

    fn new(context: &Context, _: NoSettings) -> Rc<Self> {
        Rc::new_cyclic(|this: &Weak<Self>| {
            let (power, rescan) = (this.clone(), this.clone());
            Self {
                this: this.clone(),
                context: context.clone(),
                manager: Manager::default(),
                state: RefCell::default(),
                reading: Cell::default(),
                again: Cell::default(),
                busy: Cell::default(),
                scan: Cell::default(),
                traffic: Cell::default(),
                refreshes: RefCell::default(),
                power: Row::toggle("power", "Wi-Fi", move |on| {
                    if let Some(menu) = power.upgrade() {
                        menu.turn(on);
                    }
                }),
                link: text_label(""),
                address: text_label(""),
                speed: text_label(""),
                rescan: Row::action("rescan", "Scan again", None, None, move || {
                    if let Some(menu) = rescan.upgrade() {
                        menu.scan();
                    }
                }),
                items: OnceCell::new(),
            }
        })
    }

    fn build(self: &Rc<Self>, card: &Card) {
        card.add(&self.power);
        for label in [&self.link, &self.address, &self.speed] {
            label.add_css_class("mn-text");
            card.append(label);
        }
        card.title("Networks");
        card.add(&self.rescan);
        let this: Weak<Self> = Rc::downgrade(self);
        let items = Items::new(card, &self.context, Self::NAME, "Wi-Fi", 300.0, this);
        let _ = self.items.set(items);
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![self.power.clone(), self.rescan.clone()];
        rows.extend(self.items().rows());
        rows.retain(Row::is_enabled);
        rows
    }

    fn opened(&self) {
        self.items().reset();
        self.manager.forget_profiles();
        self.traffic.take();
        self.scan.take();
        self.state.take();
        self.show();
        self.items().say("");
        let menu = self.this.clone();
        glib::spawn_future_local(async move {
            if let Some(menu) = menu.upgrade() {
                menu.read().await;
                menu.scan();
            }
        });
        let menu = self.this.clone();
        self.refreshes.replace(Some(every(REFRESH, move || {
            if let Some(menu) = menu.upgrade() {
                menu.refresh();
            }
        })));
    }

    fn closed(&self) {
        self.refreshes.take();
        self.items().close();
    }

    fn key(&self, _: Option<&Row>, key: Key) -> bool {
        self.items().key(key)
    }
}

impl Owner for WifiMenu {
    fn details(&self, key: &str) -> Vec<Detail> {
        let Some(network) = self.network(key) else {
            return Vec::new();
        };
        let state = self.state.borrow();
        let row = |id: &str, text: &str, confirm, act: fn(&Self, Network)| {
            let (menu, network) = (self.this.clone(), network.clone());
            let id = format!("{key}/{id}");
            Detail::from(Row::action(&id, text, None, confirm, move || {
                if let Some(menu) = menu.upgrade() {
                    act(&menu, network.clone());
                }
            }))
        };
        let mut rows = vec![if state.is_current(&network) {
            row("disconnect", "Disconnect", None, Self::disconnect)
        } else {
            row("connect", "Connect", None, Self::connect)
        }];
        let profiles = state.profiles_of(&network);
        let Some(profile) = profiles.first() else {
            return rows;
        };
        let bands = Band::ALL
            .into_iter()
            .filter(|band| network.bands.contains_key(band) || profile.band == Some(*band));
        let bands: Vec<Option<Band>> = [None].into_iter().chain(bands.map(Some)).collect();
        if bands.len() > 2 || profile.band.is_some() {
            for band in bands {
                let mark = if band == profile.band { "✓" } else { " " };
                let text = match band.map(|band| (band.name(), network.bands.get(&band))) {
                    None => "Any band".into(),
                    Some((name, Some(signal))) => format!("{name}  {signal}%"),
                    Some((name, None)) => format!("{name}  not in range"),
                };
                let act = match band {
                    None => |menu: &Self, network| menu.set_band(network, None),
                    Some(Band::Two) => {
                        |menu: &Self, network| menu.set_band(network, Some(Band::Two))
                    }
                    Some(Band::Five) => {
                        |menu: &Self, network| menu.set_band(network, Some(Band::Five))
                    }
                    Some(Band::Six) => {
                        |menu: &Self, network| menu.set_band(network, Some(Band::Six))
                    }
                };
                let id = format!("band-{}", band.map_or("any", Band::key));
                rows.push(row(&id, &format!("{mark} {text}"), None, act));
            }
        }
        if network.security == Security::Password {
            let act = |menu: &Self, network| menu.ask_password(network, Self::change_password);
            rows.push(row("change-password", "Change password", None, act));
        }
        let question = "Forget this network and its password?";
        rows.push(row("forget", "Forget", Some(question), Self::forget));
        rows
    }

    fn cancelled(&self) {
        self.items().close();
    }
}

fn key_of(network: &Network) -> String {
    let name: String = network.ssid.iter().map(|b| format!("{b:02x}")).collect();
    let end = if network.is_open() { "-open" } else { "" };
    name + end
}

/// A name chosen by others, on one line.
fn name_of(ssid: &[u8]) -> String {
    let name = clean(&String::from_utf8_lossy(ssid));
    if name.is_empty() { "?".into() } else { name }
}

impl WifiMenu {
    fn items(&self) -> &Items {
        self.items.get().expect("the menu is built")
    }

    fn is_open(&self) -> bool {
        self.context.is_open(Self::NAME)
    }

    fn device(&self) -> Option<Device> {
        self.state.borrow().device.clone()
    }

    fn network(&self, key: &str) -> Option<Network> {
        let state = self.state.borrow();
        let mut networks = state.networks.iter();
        networks.find(|network| key_of(network) == key).cloned()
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
            let state = self.manager.read().await;
            if !self.is_open() {
                break;
            }
            let has_device = state.device.is_some();
            let old = self.state.replace(state);
            let is_new = has_device && old.device.is_none();
            if is_new && self.busy.get() == 0 {
                self.items().say(""); // it said that there is none
            }
            self.show();
            if is_new {
                self.context.select("power"); // until now there was only Back
            }
            if !self.again.get() {
                break;
            }
        }
        self.reading.set(false);
    }

    fn show(&self) {
        let state = self.state.borrow().clone();
        self.power.set_on(state.is_on);
        self.power.set_enabled(state.device.is_some());
        self.rescan.set_enabled(state.is_on);
        self.show_scan();
        self.show_link(&state);
        if !state.is_on {
            self.items().clear();
            if state.device.is_none() && self.busy.get() == 0 {
                self.items().say(if state.is_running {
                    "No Wi-Fi adapter found"
                } else {
                    "NetworkManager isn't running"
                });
            }
            self.context.rows_changed();
            return;
        }
        let mut items: Vec<(u8, Item)> = Vec::new();
        for network in &state.networks {
            let (rank, mark) = if state.is_current(network) {
                (0, "✓")
            } else if !state.profiles_of(network).is_empty() {
                (1, "•")
            } else {
                (2, "")
            };
            let strength = network.strength;
            let open = if network.is_open() { "open  " } else { "" };
            let item = Item {
                key: key_of(network),
                name: name_of(&network.ssid),
                mark: mark.into(),
                info: format!("{open}{} {strength}%", signal_icon(strength)),
            };
            items.push((rank, item));
        }
        items.sort_by_cached_key(|(rank, item)| (*rank, item.name.to_lowercase()));
        self.items()
            .set(items.into_iter().map(|(_, item)| item).collect());
    }

    fn show_scan(&self) {
        let last_scan = self.device().map(|device| device.last_scan);
        let is_scanning = self.scan.get().is_some_and(|(before, start)| {
            last_scan == Some(before) && start.elapsed() < SCAN_TIME
        });
        if !is_scanning {
            self.scan.take();
        }
        self.rescan.set_text(if is_scanning {
            "Scanning…"
        } else {
            "Scan again"
        });
    }

    fn show_link(&self, state: &State) {
        let (Some(link), Some(device)) = (&state.link, &state.device) else {
            self.link.set_text(match state.is_on {
                true => "Not connected",
                false if state.device.is_some() => "Off",
                false => "",
            });
            self.address.set_text("");
            self.speed.set_text("");
            self.traffic.take();
            return;
        };
        let name = clean(&link.name);
        self.link.set_text(&match link.point {
            Some((frequency, speed)) => format!(
                "{name}  {} ch {}  {speed} Mbit/s",
                Band::of(frequency).name(),
                channel(frequency)
            ),
            None => format!("{name}  connecting…"),
        });
        self.address.set_text(&match &link.address {
            Some((address, gateway)) => format!("{address}  via {gateway}"),
            None => "No address yet".into(),
        });
        self.show_speed(&device.interface);
    }

    fn show_speed(&self, interface: &str) {
        let folder = self
            .context
            .paths
            .root
            .join("sys/class/net")
            .join(interface);
        let count = |name: &str| -> Option<u64> {
            let text = fs::read_to_string(folder.join("statistics").join(name));
            text.ok()?.trim().parse().ok()
        };
        let (Some(received), Some(sent)) = (count("rx_bytes"), count("tx_bytes")) else {
            self.speed.set_text("");
            return;
        };
        let now = Instant::now();
        let Some((then, old_received, old_sent)) = self.traffic.get() else {
            self.traffic.set(Some((now, received, sent)));
            self.speed.set_text("↓ …   ↑ …");
            return;
        };
        let seconds = (now - then).as_secs_f64();
        if seconds > 0.2 {
            self.traffic.set(Some((now, received, sent)));
            let speed = |new: u64, old: u64| rate(new.saturating_sub(old) as f64 / seconds);
            let (down, up) = (speed(received, old_received), speed(sent, old_sent));
            self.speed.set_text(&format!("↓ {down}   ↑ {up}"));
        }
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
        });
    }

    fn turn(&self, on: bool) {
        let to = if on { "on" } else { "off" };
        self.run(
            &format!("Turning Wi-Fi {to}…"),
            async move |menu| match menu.manager.turn(on).await {
                Ok(()) => String::new(),
                Err(error) => format!("Couldn't change Wi-Fi: {}", reason(&error)),
            },
        );
    }

    fn scan(&self) {
        let is_on = self.state.borrow().is_on;
        let (Some(device), Some(menu)) = (self.device().filter(|_| is_on), self.this.upgrade())
        else {
            return;
        };
        self.scan.set(Some((device.last_scan, Instant::now())));
        self.show_scan();
        glib::spawn_future_local(async move {
            if menu.manager.scan(&device).await.is_err() {
                // One ran just before, so the list is up to date.
                menu.scan.take();
                menu.show_scan();
            }
        });
    }

    fn connect(&self, network: Network) {
        let Some(device) = self.device() else { return };
        let profiles = self.state.borrow().profiles_of(&network);
        let name = name_of(&network.ssid);
        if let Some(profile) = profiles.first() {
            let path = profile.path.clone();
            self.run(&format!("Connecting to {name}…"), async move |menu| {
                if menu.manager.activate(&path, &device).await {
                    format!("Connected to {name}")
                } else if network.security == Security::Password {
                    format!("Couldn't connect to {name}. Has its password changed?")
                } else {
                    format!("Couldn't connect to {name}")
                }
            });
            return;
        }
        match network.security {
            Security::Password => self.ask_password(network, Self::join_with),
            Security::Open => self.join(network, None),
            Security::Enterprise => {
                self.items().say("Needs a user name; add it with nmcli");
            }
            Security::Wep => {
                self.items().say("Uses old WEP security; add it with nmcli");
            }
        }
    }

    /// Ask for a network's password, and use it.
    fn ask_password(&self, network: Network, act: fn(&Self, Network, String)) {
        let (menu, key) = (self.this.clone(), key_of(&network));
        let hint = format!("Password for {}", name_of(&network.ssid));
        let entry = Row::entry(&format!("{key}/password"), &hint, "", true, move |text| {
            let Some(menu) = menu.upgrade() else { return };
            if is_password(text) {
                act(&menu, network.clone(), text.to_owned());
            } else {
                menu.items().say("The password needs 8 to 63 characters");
            }
        });
        self.items().ask(&key, vec![entry.into()], true);
    }

    fn ask_again(&self, network: Network, act: fn(&Self, Network, String)) {
        if self.is_open() && !self.items().is_asking() {
            self.ask_password(network, act);
        }
    }

    /// Give a saved network another password, and connect.
    fn change_password(&self, network: Network, password: String) {
        let profile = self.state.borrow().profiles_of(&network);
        let (Some(profile), Some(device)) = (profile.into_iter().next(), self.device()) else {
            return;
        };
        let name = name_of(&network.ssid);
        self.run(&format!("Connecting to {name}…"), async move |menu| {
            let manager = &menu.manager;
            if let Err(error) = manager.set_password(&profile.path, &password).await {
                let reason = reason(&error);
                return format!("Couldn't change the password of {name}: {reason}");
            }
            if manager.activate(&profile.path, &device).await {
                return format!("Connected to {name}");
            }
            menu.ask_again(network, Self::change_password);
            format!("Couldn't connect to {name}. Is the password right?")
        });
    }

    fn join_with(&self, network: Network, password: String) {
        self.join(network, Some(password));
    }

    fn join(&self, network: Network, password: Option<String>) {
        let Some(device) = self.device() else { return };
        let name = name_of(&network.ssid);
        self.run(&format!("Connecting to {name}…"), async move |menu| {
            let failed = format!("Couldn't connect to {name}");
            let joined = menu
                .manager
                .join(&network, password.as_deref(), &device)
                .await;
            match joined {
                Ok(true) => format!("Connected to {name}"),
                Ok(false) if password.is_some() => {
                    menu.ask_again(network, Self::join_with);
                    format!("{failed}. Is the password right?")
                }
                Ok(false) => failed,
                Err(error) => format!("{failed}: {}", reason(&error)),
            }
        });
    }

    fn disconnect(&self, network: Network) {
        let Some(link) = self.state.borrow().link.clone() else {
            return;
        };
        let name = name_of(&network.ssid);
        self.run(
            &format!("Disconnecting from {name}…"),
            async move |menu| match menu.manager.disconnect(&link).await {
                Ok(()) => format!("Disconnected from {name}"),
                Err(error) => format!("Couldn't disconnect from {name}: {}", reason(&error)),
            },
        );
    }

    fn forget(&self, network: Network) {
        let profiles = self.state.borrow().profiles_of(&network);
        let name = name_of(&network.ssid);
        self.run(&format!("Forgetting {name}…"), async move |menu| {
            let mut end = format!("Forgot {name}");
            for profile in profiles {
                if let Err(error) = menu.manager.delete(&profile.path).await {
                    end = format!("Couldn't forget {name}: {}", reason(&error));
                }
            }
            end
        });
    }

    /// Limit a network to a band. If that doesn't work, go back to the old one.
    fn set_band(&self, network: Network, band: Option<Band>) {
        let state = self.state.borrow();
        let profile = state.profiles_of(&network).into_iter().next();
        let (Some(profile), Some(device)) = (profile, state.device.clone()) else {
            return;
        };
        if profile.band == band {
            return;
        }
        let is_current = state.is_current(&network);
        drop(state);
        let name = name_of(&network.ssid);
        let label = |band: Option<Band>| band.map_or("any band", Band::name);
        let to = label(band);
        self.run(&format!("Switching {name} to {to}…"), async move |menu| {
            let manager = &menu.manager;
            if let Err(error) = manager.set_band(&profile.path, band).await {
                return format!("Couldn't switch {name} to {to}: {}", reason(&error));
            }
            if !is_current {
                return format!("{name} will use {to}");
            }
            if manager.activate(&profile.path, &device).await {
                return format!("{name} now uses {to}");
            }
            let is_back = manager.set_band(&profile.path, profile.band).await.is_ok()
                && manager.activate(&profile.path, &device).await;
            if is_back {
                let old = label(profile.band);
                format!("{to} didn't work, so {name} is back on {old}")
            } else {
                format!("{to} didn't work and {name} couldn't reconnect")
            }
        });
    }
}
