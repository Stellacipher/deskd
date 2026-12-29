use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use deskd_testing::Desk;
use deskd_testing::bus::{Bus, Managed, Object};
use deskd_ui::dbus::{no_path, path};
use deskd_ui::gdk::Key;
use deskd_ui::glib::prelude::*;
use deskd_ui::glib::{self, Variant};
use deskd_wifi::WifiMenu;

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/3";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";

const PSK: u32 = 0x100;
const EAP: u32 = 0x200;

type Settings = HashMap<String, HashMap<String, Variant>>;

/// Stands in for NetworkManager.
struct Fake {
    bus: Bus,
    all: Managed,
    calls: RefCell<Vec<String>>,
    /// How new connections end: 2 is connected, 4 is failed, 1 is still trying.
    ends: Cell<u32>,
    /// Only this band works, if set.
    only: RefCell<Option<String>>,
    count: Cell<u32>,
    device: RefCell<Option<Rc<Object>>>,
    wireless: RefCell<Option<Rc<Object>>>,
    active: RefCell<Option<Rc<Object>>>,
    saved: RefCell<HashMap<String, Settings>>,
}

impl Fake {
    fn new(bus: Bus) -> Rc<Self> {
        let all = bus.managed("/org/freedesktop");
        Rc::new(Self {
            bus,
            all,
            calls: RefCell::default(),
            ends: Cell::new(2),
            only: RefCell::default(),
            count: Cell::default(),
            device: RefCell::default(),
            wireless: RefCell::default(),
            active: RefCell::default(),
            saved: RefCell::default(),
        })
    }

    fn calls(&self) -> Vec<String> {
        self.calls.take()
    }

    fn add(
        self: &Rc<Self>,
        path: &str,
        interface: &str,
        members: &str,
        answer: impl Fn(&Rc<Self>, &str, &Variant) -> Option<Variant> + 'static,
    ) -> Rc<Object> {
        // Weak, or the bus would outlive the test.
        let fake = Rc::downgrade(self);
        let object = self
            .bus
            .object(path, interface, members, move |name, arguments| {
                Ok(answer(&fake.upgrade().unwrap(), name, arguments))
            });
        self.all.add(&object);
        object
    }

    fn start(self: &Rc<Self>) {
        let methods = "<property name='WirelessEnabled' type='b' access='readwrite'/>
            <method name='ActivateConnection'><arg type='o' direction='in'/>
                <arg type='o' direction='in'/><arg type='o' direction='in'/>
                <arg type='o' direction='out'/></method>
            <method name='AddAndActivateConnection'><arg type='a{sa{sv}}' direction='in'/>
                <arg type='o' direction='in'/><arg type='o' direction='in'/>
                <arg type='o' direction='out'/><arg type='o' direction='out'/></method>
            <method name='DeactivateConnection'><arg type='o' direction='in'/></method>";
        let manager = self.add(ROOT, NM, methods, |fake, name, arguments| {
            let first = arguments.child_value(0);
            match name {
                "ActivateConnection" => {
                    let profile = first.str().unwrap().to_owned();
                    fake.calls.borrow_mut().push(format!("activate {profile}"));
                    fake.connect(&profile);
                    Some(Variant::tuple_from_iter([path(ACTIVE)]))
                }
                "AddAndActivateConnection" => {
                    let settings: Settings = first.get().unwrap();
                    let ssid: Vec<u8> = settings["802-11-wireless"]["ssid"].get().unwrap();
                    let password = settings.get("802-11-wireless-security");
                    let password = password.and_then(|all| all["psk"].get::<String>());
                    let point = arguments.child_value(2).str().unwrap().to_owned();
                    let ssid = String::from_utf8(ssid).unwrap();
                    let call = format!("join {ssid} {password:?} {point}");
                    fake.calls.borrow_mut().push(call);
                    let profile = fake.save(&ssid, None, 9);
                    fake.connect(&profile);
                    Some(Variant::tuple_from_iter([path(&profile), path(ACTIVE)]))
                }
                _ => {
                    fake.calls.borrow_mut().push("deactivate".into());
                    fake.end();
                    None
                }
            }
        });
        manager.set("WirelessEnabled", true);
        self.bus.own(NM);
    }

    fn plug_in(self: &Rc<Self>) {
        let device = self.add(DEVICE, &format!("{NM}.Device"), "", |_, _, _| None);
        device.set("DeviceType", 2_u32);
        device.set("Interface", "wlan0");
        device.set("ActiveConnection", no_path());
        self.device.replace(Some(device));
        let scan = "<method name='RequestScan'><arg type='a{sv}' direction='in'/></method>";
        let interface = format!("{NM}.Device.Wireless");
        let wireless = self.add(DEVICE, &interface, scan, |fake, _, _| {
            fake.calls.borrow_mut().push("scan".into());
            None
        });
        wireless.set("LastScan", 5_i64);
        wireless.set("Bitrate", 866_000_u32);
        wireless.set("ActiveAccessPoint", path("/point/0"));
        let mut points = Vec::new();
        for (ssid, strength, frequency, flags, rsn) in [
            ("Home", 62_u8, 5180_u32, 1_u32, PSK),
            ("Home", 81, 2412, 1, PSK),
            ("New", 45, 2437, 1, PSK),
            ("cafe", 30, 2462, 0, 0),
            ("Office", 25, 5500, 1, EAP),
            ("Attic", 10, 2412, 1, 0),
            ("", 99, 2412, 0, 0),
            // Pretends to be the one with a password.
            ("New", 90, 2412, 0, 0),
        ] {
            let name = format!("/point/{}", points.len());
            let point = self.add(&name, &format!("{NM}.AccessPoint"), "", |_, _, _| None);
            point.set("Ssid", ssid.as_bytes().to_vec());
            point.set("Strength", strength);
            point.set("Frequency", frequency);
            point.set("Flags", flags);
            point.set("WpaFlags", 0_u32);
            point.set("RsnFlags", rsn);
            points.push(glib::variant::ObjectPath::try_from(name).unwrap());
        }
        wireless.set("AccessPoints", points);
        self.wireless.replace(Some(wireless));
    }

    fn save(self: &Rc<Self>, ssid: &str, band: Option<&str>, used: u64) -> String {
        self.count.set(self.count.get() + 1);
        let name = format!("{ROOT}/Settings/{}", self.count.get());
        let mut wireless = HashMap::from([("ssid".into(), ssid.as_bytes().to_vec().to_variant())]);
        if let Some(band) = band {
            wireless.insert("band".into(), band.to_variant());
        }
        let connection = HashMap::from([
            ("timestamp".into(), used.to_variant()),
            ("id".into(), ssid.to_variant()),
        ]);
        let mut settings: Settings = [
            ("802-11-wireless".into(), wireless),
            ("connection".into(), connection),
        ]
        .into();
        if ssid != "cafe" {
            let security = HashMap::from([("key-mgmt".into(), "wpa-psk".to_variant())]);
            settings.insert("802-11-wireless-security".into(), security);
        }
        self.saved.borrow_mut().insert(name.clone(), settings);
        let methods = "<method name='GetSettings'><arg type='a{sa{sv}}' direction='out'/></method>
            <method name='Update'><arg type='a{sa{sv}}' direction='in'/></method>
            <method name='Delete'/>";
        let interface = format!("{NM}.Settings.Connection");
        let me = name.clone();
        self.add(
            &name,
            &interface,
            methods,
            move |fake, method, arguments| match method {
                "GetSettings" => {
                    let settings = fake.saved.borrow().get(&me).cloned();
                    let settings = settings.unwrap_or_default().to_variant(); // just deleted
                    Some(Variant::tuple_from_iter([settings]))
                }
                "Update" => {
                    let settings: Settings = arguments.child_value(0).get().unwrap();
                    assert!(settings["connection"].contains_key("id"), "nothing is lost");
                    let band = settings["802-11-wireless"].get("band");
                    let band = band.and_then(|band| band.get::<String>());
                    let security = settings.get("802-11-wireless-security");
                    let password = security.and_then(|all| all.get("psk")?.get::<String>());
                    let call = match password {
                        Some(password) => format!("password {password} band {band:?}"),
                        None => format!("band {band:?}"),
                    };
                    fake.calls.borrow_mut().push(call);
                    fake.saved.borrow_mut().insert(me.clone(), settings);
                    None
                }
                _ => {
                    fake.calls.borrow_mut().push(format!("delete {me}"));
                    fake.saved.borrow_mut().remove(&me);
                    let (all, me) = (fake.all.clone(), me.clone());
                    glib::idle_add_local_once(move || all.remove(&me));
                    None
                }
            },
        );
        name
    }

    fn end(&self) {
        if self.active.take().is_some() {
            self.all.remove(ACTIVE);
        }
        let device = self.device.borrow();
        device.as_ref().unwrap().set("ActiveConnection", no_path());
    }

    fn connect(self: &Rc<Self>, profile: &str) {
        self.end();
        let saved = self.saved.borrow()[profile].clone();
        let band = saved["802-11-wireless"].get("band");
        let band = band.and_then(|band| band.get::<String>());
        let is_wrong =
            self.only.borrow().is_some() && band.is_some() && band != *self.only.borrow();
        let state = "<property name='State' type='u' access='read'/>";
        let interface = format!("{NM}.Connection.Active");
        let active = self.add(ACTIVE, &interface, state, |_, _, _| None);
        active.set("State", if is_wrong { 4 } else { self.ends.get() });
        active.set("Id", saved["connection"]["id"].get::<String>().unwrap());
        active.set("Connection", path(profile));
        active.set("Ip4Config", path("/ip/1"));
        self.active.replace(Some(active));
        let device = self.device.borrow();
        device
            .as_ref()
            .unwrap()
            .set("ActiveConnection", path(ACTIVE));
    }
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn wifi() {
    let bus = Bus::new();
    let desk = Desk::new();
    let fake = Fake::new(bus);
    desk.add::<WifiMenu>();

    // Before anything is there.
    desk.open("wifi");
    desk.wait("a reason", || desk.shows("NetworkManager isn't running"));
    fake.start();
    desk.wait("the service", || desk.shows("No Wi-Fi adapter found"));
    assert_eq!(desk.selected(), "← Back", "nothing else to do");
    fake.plug_in();
    desk.wait("the adapter", || !desk.shows("No Wi-Fi adapter found"));
    assert!(desk.selected().starts_with("Wi-Fi"));
    desk.tap(Key::Escape);
    fake.calls();

    fake.save("Home", None, 3);
    let home = fake.save("Home", None, 7);
    let ip = fake.add("/ip/1", &format!("{NM}.IP4Config"), "", |_, _, _| None);
    let address = HashMap::from([("address".to_owned(), "10.0.0.7".to_variant())]);
    ip.set("AddressData", vec![address]);
    ip.set("Gateway", "10.0.0.1");
    fake.connect(&home);
    let bytes = |name: &str, count: u64| {
        let folder = "root/sys/class/net/wlan0/statistics";
        desk.write(&format!("{folder}/{name}"), format!("{count}\n"));
    };
    bytes("rx_bytes", 1000);
    bytes("tx_bytes", 1000);

    // The connection, and the networks in order.
    desk.open("wifi");
    desk.wait("the networks", || desk.shows("Office"));
    assert!(desk.shows("Home  5 GHz ch 36  866 Mbit/s"));
    assert!(desk.shows("10.0.0.7  via 10.0.0.1") && desk.shows("↓ …   ↑ …"));
    assert!(!desk.shows("isn't running") && !desk.shows("99%"));
    let open = |strength: &str| {
        let texts = desk.texts();
        let mut texts = texts.iter().filter(|text| text.ends_with(strength));
        texts.next().unwrap().starts_with("open")
    };
    assert!(open(" 90%") && open(" 30%") && !open(" 45%") && !open(" 81%"));
    let texts = desk.texts();
    let place = |name: &str| texts.iter().position(|text| text == name).unwrap();
    let places = ["Home", "Attic", "cafe", "New", "Office"].map(place);
    assert!(places.is_sorted(), "{texts:?}");
    desk.wait("the scan", || desk.shows("Scanning…"));
    let wireless = fake.wireless.borrow().clone().unwrap();
    wireless.set("LastScan", 6_i64);
    desk.wait("its end", || desk.shows("Scan again"));
    assert_eq!(fake.calls(), ["scan"]);
    bytes("rx_bytes", 90_000_000);
    desk.wait("the speed", || desk.shows("MB/s   ↑ 0 B/s"));
    desk.check_sizes();
    let scans = fake.calls();
    assert!(scans.iter().all(|call| call == "scan"), "one per opening");

    // The ones that can't be joined here.
    desk.go_to("Office");
    desk.enter();
    desk.go_to("Connect");
    desk.enter();
    assert!(desk.shows("Needs a user name"));
    desk.go_to("Attic");
    desk.enter();
    desk.go_to("Connect");
    desk.enter();
    assert!(desk.shows("Uses old WEP security"));
    assert_eq!(fake.calls(), Vec::<String>::new());

    // A password: too short, wrong, then right.
    desk.go_to("New");
    desk.enter();
    desk.go_to("Connect");
    desk.enter();
    desk.wait("the question", || {
        desk.selected().contains("Password for New")
    });
    desk.fill_in("short");
    desk.enter();
    assert!(desk.shows("8 to 63 characters"));
    fake.ends.set(4);
    desk.fill_in("wrong password");
    desk.enter();
    desk.wait("the failure", || {
        desk.shows("Couldn't connect to New. Is the password right?")
    });
    let new = format!("{ROOT}/Settings/3");
    let join = |password: &str| format!("join New Some(\"{password}\") /point/2");
    let expected = [join("wrong password"), format!("delete {new}")];
    assert_eq!(fake.calls(), expected);
    desk.wait("the question again", || {
        desk.selected().contains("Password for New")
    });
    fake.ends.set(1);
    desk.fill_in("right password");
    desk.enter();
    desk.wait("the attempt", || !fake.calls.borrow().is_empty());
    desk.idle(Duration::from_millis(300));
    assert!(desk.shows("Connecting to New…"));
    fake.active.borrow().as_ref().unwrap().set("State", 2_u32);
    desk.wait("the end", || desk.shows("Connected to New"));
    assert_eq!(fake.calls(), [join("right password")]);
    assert_eq!(fake.saved.borrow().len(), 3, "it is saved now");
    let count = |mark: &str| desk.texts().iter().filter(|text| *text == mark).count();
    assert_eq!(count("✓"), 1, "not also the open one");

    // An open one. The menu is closed meanwhile.
    fake.ends.set(1);
    desk.go_to("cafe");
    desk.enter();
    desk.go_to("Connect");
    desk.enter();
    desk.wait("the attempt", || !fake.calls.borrow().is_empty());
    assert_eq!(fake.calls(), ["join cafe None /point/3"]);
    desk.tap(Key::Escape);
    assert_eq!(desk.host.current(), None);
    fake.active.borrow().as_ref().unwrap().set("State", 2_u32);
    desk.wait("a notification", || {
        desk.notes().iter().any(|n| n.contains("Connected to cafe"))
    });

    // Back to a known one: with the profile used last.
    fake.ends.set(2);
    desk.open("wifi");
    desk.wait("the networks", || desk.shows("Home"));
    desk.go_to("Home");
    desk.enter();
    desk.go_to("Connect");
    desk.enter();
    desk.wait("the end", || desk.shows("Connected to Home"));
    let calls = fake.calls();
    assert!(calls.contains(&format!("activate {home}")), "{calls:?}");

    // A band that doesn't work, then one that does.
    fake.only.replace(Some("bg".into()));
    desk.go_to("Home");
    desk.enter();
    desk.wait("the bands", || desk.shows("✓ Any band"));
    desk.go_to("5 GHz  62%");
    desk.enter();
    desk.wait("the way back", || {
        desk.shows("5 GHz didn't work, so Home is back on any band")
    });
    let activate = format!("activate {home}");
    let expected = ["band Some(\"a\")", &activate, "band None", &activate];
    assert_eq!(fake.calls(), expected);
    desk.go_to("Home");
    desk.enter();
    desk.go_to("2.4 GHz  81%");
    desk.enter();
    desk.wait("the end", || desk.shows("Home now uses 2.4 GHz"));
    fake.calls();

    // Its password changed. The rest of the profile stays.
    fake.ends.set(4);
    desk.go_to("Home");
    desk.enter();
    desk.wait("the new mark", || desk.shows("✓ 2.4 GHz"));
    desk.go_to("Disconnect");
    desk.enter();
    desk.wait("the end", || desk.shows("Disconnected from Home"));
    desk.go_to("Home");
    desk.enter();
    desk.go_to("Connect");
    desk.enter();
    desk.wait("the failure", || {
        desk.shows("Couldn't connect to Home. Has its password changed?")
    });
    fake.calls();
    desk.go_to("Home");
    desk.enter();
    desk.go_to("Change password");
    desk.enter();
    desk.wait("the question", || {
        desk.selected().contains("Password for Home")
    });
    desk.fill_in("short");
    desk.enter();
    assert!(desk.shows("8 to 63 characters"));
    let set = |password: &str| {
        [
            format!("password {password} band Some(\"bg\")"),
            activate.clone(),
        ]
    };
    desk.fill_in("still wrong");
    desk.enter();
    desk.wait("the failure", || {
        desk.shows("Couldn't connect to Home. Is the password right?")
    });
    assert_eq!(fake.calls(), set("still wrong"));
    desk.wait("the question again", || {
        desk.selected().contains("Password for Home")
    });
    fake.ends.set(2);
    desk.fill_in("new password");
    desk.enter();
    desk.wait("the end", || desk.shows("Connected to Home"));
    assert_eq!(fake.calls(), set("new password"));

    // Disconnect, and forget all its profiles.
    desk.go_to("Home");
    desk.enter();
    desk.wait("the new mark", || desk.shows("✓ 2.4 GHz"));
    desk.go_to("Disconnect");
    desk.enter();
    desk.wait("the end", || desk.shows("Disconnected from Home"));
    desk.wait("the state", || desk.shows("Not connected"));
    assert_eq!(fake.calls(), ["deactivate"]);
    desk.go_to("Home");
    desk.enter();
    desk.go_to("Forget");
    desk.enter();
    assert!(desk.shows("Forget this network and its password?"));
    assert_eq!(fake.calls(), Vec::<String>::new(), "it asks first");
    desk.tap(Key::y);
    desk.wait("the end", || desk.shows("Forgot Home"));
    let delete = |id: u32| format!("delete {ROOT}/Settings/{id}");
    assert_eq!(fake.calls(), [delete(2), delete(1)]);

    // Off.
    desk.go_to("Wi-Fi");
    desk.enter();
    desk.wait("the change", || desk.shows("Off") && !desk.shows("Office"));
    assert_eq!(desk.selected().split(' ').next(), Some("Wi-Fi"));
}
