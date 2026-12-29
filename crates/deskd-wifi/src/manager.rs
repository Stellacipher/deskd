//! NetworkManager: what it knows, and what it can be asked to do.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deskd_ui::dbus::{Objects, Service, no_path, path};
use deskd_ui::glib::variant::{ToVariant, Variant};
use deskd_ui::glib::{self};

use crate::network::{AccessPoint, Band, Network, Security, group};

const SERVICE: Service = Service {
    name: "org.freedesktop.NetworkManager",
    manager: "/org/freedesktop",
};
const ROOT: &str = "/org/freedesktop/NetworkManager";
const MANAGER: &str = "org.freedesktop.NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const ADDRESSES: &str = "org.freedesktop.NetworkManager.IP4Config";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";

/// The section of a profile with its password.
const SECURITY: &str = "802-11-wireless-security";

const WIFI: u32 = 2;
const ACTIVATING: u32 = 1;
const ACTIVATED: u32 = 2;

const CONNECT_TIME: Duration = Duration::from_secs(45);
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// A profile's settings by section and name, as NetworkManager has them.
type Settings = HashMap<String, HashMap<String, Variant>>;

/// A network that is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub path: String,
    pub ssid: Vec<u8>,
    /// Whether it is for a network without a password.
    pub is_open: bool,
    /// The only band it may use, if there is one.
    pub band: Option<Band>,
    pub last_used: u64,
}

/// The connection of the Wi-Fi device.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub path: String,
    pub ssid: Vec<u8>,
    pub is_open: bool,
    pub name: String,
    /// The frequency and the speed in Mbit/s, once it has an access point.
    pub point: Option<(u32, u32)>,
    /// The address and the gateway.
    pub address: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub path: String,
    /// Its name in the system, such as wlan0.
    pub interface: String,
    pub last_scan: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub is_running: bool,
    pub device: Option<Device>,
    pub is_on: bool,
    pub networks: Vec<Network>,
    pub link: Option<Link>,
    /// Last used first.
    pub profiles: Vec<Profile>,
}

impl State {
    pub fn profiles_of(&self, network: &Network) -> Vec<Profile> {
        let profiles = self
            .profiles
            .iter()
            .filter(|profile| profile.ssid == network.ssid && profile.is_open == network.is_open());
        profiles.cloned().collect()
    }

    pub fn is_current(&self, network: &Network) -> bool {
        self.link
            .as_ref()
            .is_some_and(|link| link.ssid == network.ssid && link.is_open == network.is_open())
    }
}

#[derive(Clone, Default)]
pub struct Manager {
    /// The profiles' settings, which aren't among the objects' properties. None: this
    /// isn't about a network to join.
    known: Rc<RefCell<HashMap<String, Option<Profile>>>>,
}

impl Manager {
    /// Read the profiles again, as they may have changed.
    pub fn forget_profiles(&self) {
        self.known.take();
    }

    pub async fn read(&self) -> State {
        let Ok(objects) = SERVICE.objects().await else {
            return State::default();
        };
        let mut profiles = Vec::new();
        for path in objects.paths(PROFILE) {
            let known = self.known.borrow().get(&path).cloned();
            let profile = match known {
                Some(profile) => profile,
                None => {
                    let Ok(settings) = settings(&path).await else {
                        continue; // it went away meanwhile
                    };
                    let profile = profile(&path, &settings);
                    self.known.borrow_mut().insert(path, profile.clone());
                    profile
                }
            };
            profiles.extend(profile);
        }
        profiles.sort_by_key(|profile| std::cmp::Reverse(profile.last_used));
        state(&objects, profiles)
    }

    pub async fn turn(&self, on: bool) -> Result<(), glib::Error> {
        SERVICE
            .set(ROOT, MANAGER, "WirelessEnabled", &on.to_variant())
            .await
    }

    /// Fails if one ran just before, for example.
    pub async fn scan(&self, device: &Device) -> Result<(), glib::Error> {
        let options = HashMap::<String, Variant>::new();
        let arguments = (options,).to_variant();
        let scan = SERVICE.call(&device.path, WIRELESS, "RequestScan", Some(&arguments), -1);
        scan.await.map(|_| ())
    }

    /// Connect with a profile. Returns whether that worked.
    pub async fn activate(&self, profile: &str, device: &Device) -> bool {
        let arguments = [path(profile), path(&device.path), no_path()];
        let arguments = Variant::tuple_from_iter(arguments);
        let answer = SERVICE.call(ROOT, MANAGER, "ActivateConnection", Some(&arguments), -1);
        let works = match answer.await {
            Ok(answer) => is_connected(&text(&answer, 0)).await,
            Err(_) => false,
        };
        self.forget_profiles(); // it was used last now
        works
    }

    /// Connect to a network that has no profile yet, which gives it one. Returns whether
    /// that worked.
    pub async fn join(
        &self,
        network: &Network,
        password: Option<&str>,
        device: &Device,
    ) -> Result<bool, glib::Error> {
        let mut settings = Settings::new();
        let wireless = HashMap::from([("ssid".to_owned(), network.ssid.to_variant())]);
        settings.insert("802-11-wireless".into(), wireless);
        if let Some(password) = password {
            // NetworkManager fills in the rest from the access point.
            let security = HashMap::from([("psk".to_owned(), password.to_variant())]);
            settings.insert(SECURITY.into(), security);
        }
        let arguments = [
            settings.to_variant(),
            path(&device.path),
            path(&network.point),
        ];
        let arguments = Variant::tuple_from_iter(arguments);
        let method = "AddAndActivateConnection";
        let answer = SERVICE
            .call(ROOT, MANAGER, method, Some(&arguments), -1)
            .await?;
        let works = is_connected(&text(&answer, 1)).await;
        if !works {
            // Don't keep a profile that never worked: it would hide the question for the
            // password next time.
            let _ = self.delete(&text(&answer, 0)).await;
        }
        self.forget_profiles();
        Ok(works)
    }

    pub async fn disconnect(&self, link: &Link) -> Result<(), glib::Error> {
        let arguments = Variant::tuple_from_iter([path(&link.path)]);
        let answer = SERVICE.call(ROOT, MANAGER, "DeactivateConnection", Some(&arguments), -1);
        answer.await.map(|_| ())
    }

    pub async fn delete(&self, profile: &str) -> Result<(), glib::Error> {
        let answer = SERVICE.call(profile, PROFILE, "Delete", None, -1).await;
        self.forget_profiles();
        answer.map(|_| ())
    }

    pub async fn set_password(&self, profile: &str, password: &str) -> Result<(), glib::Error> {
        let mut settings = settings(profile).await?;
        let security = settings.entry(SECURITY.into()).or_default();
        security.insert("psk".into(), password.to_variant());
        // Have NetworkManager save it. Another program may have kept it so far.
        security.insert("psk-flags".into(), 0_u32.to_variant());
        self.update(profile, settings).await
    }

    /// Limit a profile to a band, or to none.
    pub async fn set_band(&self, profile: &str, band: Option<Band>) -> Result<(), glib::Error> {
        let mut settings = settings(profile).await?;
        let wireless = settings.entry("802-11-wireless".into()).or_default();
        match band {
            Some(band) => wireless.insert("band".into(), band.key().to_variant()),
            None => wireless.remove("band"),
        };
        // Its password isn't in there. NetworkManager keeps the one it has then.
        self.update(profile, settings).await
    }

    async fn update(&self, profile: &str, settings: Settings) -> Result<(), glib::Error> {
        let arguments = (settings,).to_variant();
        let answer = SERVICE.call(profile, PROFILE, "Update", Some(&arguments), -1);
        let answer = answer.await;
        self.forget_profiles();
        answer.map(|_| ())
    }
}

/// A string or a path in an answer.
fn text(answer: &Variant, at: usize) -> String {
    if at >= answer.n_children() {
        return String::new();
    }
    let value = answer.child_value(at);
    value.str().unwrap_or_default().to_owned()
}

async fn settings(profile: &str) -> Result<Settings, glib::Error> {
    let answer = SERVICE
        .call(profile, PROFILE, "GetSettings", None, -1)
        .await?;
    Ok(answer.child_value(0).get().unwrap_or_default())
}

fn profile(path: &str, settings: &Settings) -> Option<Profile> {
    let wireless = settings.get("802-11-wireless")?;
    let mode = wireless.get("mode").and_then(Variant::str);
    if mode.is_some_and(|mode| mode != "infrastructure") {
        return None; // a hotspot of this computer
    }
    let band = wireless.get("band").and_then(Variant::str);
    let used = settings.get("connection")?.get("timestamp");
    let security = settings.get(SECURITY);
    let kind = security.and_then(|security| security.get("key-mgmt")?.str());
    Some(Profile {
        path: path.to_owned(),
        ssid: wireless.get("ssid")?.get()?,
        // OWE encrypts, but lets everyone in.
        is_open: security.is_none() || kind == Some("owe"),
        band: band.and_then(Band::parse),
        last_used: used.and_then(Variant::get).unwrap_or(0),
    })
}

/// Wait until a connection works. False: it failed, or took too long.
async fn is_connected(active: &str) -> bool {
    let start = Instant::now();
    while start.elapsed() < CONNECT_TIME {
        let arguments = (ACTIVE, "State").to_variant();
        let properties = "org.freedesktop.DBus.Properties";
        let answer = SERVICE.call(active, properties, "Get", Some(&arguments), -1);
        // It goes away when it ends.
        let state = answer.await.ok().and_then(|answer| {
            let value = answer.child_value(0).as_variant()?;
            value.get::<u32>()
        });
        match state {
            Some(ACTIVATED) => return true,
            Some(state) if state <= ACTIVATING => glib::timeout_future(LOOK_AGAIN).await,
            _ => return false,
        }
    }
    false
}

fn state(objects: &Objects, profiles: Vec<Profile>) -> State {
    let mut state = State {
        is_running: true,
        profiles,
        ..State::default()
    };
    let is_wifi = |path: &String| objects.get(path, DEVICE, "DeviceType") == Some(WIFI);
    let Some(device) = objects.paths(DEVICE).into_iter().find(is_wifi) else {
        return state;
    };
    state.is_on = objects.get(ROOT, MANAGER, "WirelessEnabled") == Some(true);
    if state.is_on {
        let points = object_paths(objects, &device, WIRELESS, "AccessPoints");
        let points = points.iter().filter_map(|path| point(objects, path));
        state.networks = group(points.collect());
        state.link = link(objects, &device, &state.profiles);
    }
    state.device = Some(Device {
        interface: objects
            .get(&device, DEVICE, "Interface")
            .unwrap_or_default(),
        last_scan: objects.get(&device, WIRELESS, "LastScan").unwrap_or(0),
        path: device,
    });
    state
}

fn object_paths(objects: &Objects, path: &str, interface: &str, name: &str) -> Vec<String> {
    let paths: Option<Vec<glib::variant::ObjectPath>> = objects.get(path, interface, name);
    let paths = paths.unwrap_or_default().into_iter();
    paths.map(|path| path.as_str().to_owned()).collect()
}

fn object_path(objects: &Objects, path: &str, interface: &str, name: &str) -> Option<String> {
    let path: glib::variant::ObjectPath = objects.get(path, interface, name)?;
    Some(path.as_str().to_owned()).filter(|path| path != "/")
}

fn point(objects: &Objects, path: &str) -> Option<AccessPoint> {
    let flags = |name| objects.get(path, POINT, name).unwrap_or(0);
    Some(AccessPoint {
        path: path.to_owned(),
        ssid: objects.get(path, POINT, "Ssid")?,
        strength: objects.get(path, POINT, "Strength")?,
        frequency: objects.get(path, POINT, "Frequency")?,
        security: Security::of(flags("Flags"), flags("WpaFlags"), flags("RsnFlags")),
    })
}

fn link(objects: &Objects, device: &str, profiles: &[Profile]) -> Option<Link> {
    let active = object_path(objects, device, DEVICE, "ActiveConnection")?;
    let state: u32 = objects.get(&active, ACTIVE, "State")?;
    if ![ACTIVATING, ACTIVATED].contains(&state) {
        return None;
    }
    let profile = object_path(objects, &active, ACTIVE, "Connection")?;
    let profile = profiles.iter().find(|known| known.path == profile)?;
    let point = object_path(objects, device, WIRELESS, "ActiveAccessPoint");
    let frequency = point.and_then(|point| objects.get(&point, POINT, "Frequency"));
    let speed: u32 = objects.get(device, WIRELESS, "Bitrate").unwrap_or(0);
    let config = object_path(objects, &active, ACTIVE, "Ip4Config");
    let address = config.and_then(|config| {
        let all: Vec<HashMap<String, Variant>> = objects.get(&config, ADDRESSES, "AddressData")?;
        let address = all.first()?.get("address")?.get()?;
        let gateway: Option<String> = objects.get(&config, ADDRESSES, "Gateway");
        let gateway = gateway.filter(|gateway| !gateway.is_empty());
        Some((address, gateway.unwrap_or("?".into())))
    });
    Some(Link {
        ssid: profile.ssid.clone(),
        is_open: profile.is_open,
        name: objects.get(&active, ACTIVE, "Id").unwrap_or_default(),
        point: frequency.map(|frequency| (frequency, speed / 1000)),
        address,
        path: active,
    })
}
