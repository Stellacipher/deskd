use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use deskd_bluetooth::BluetoothMenu;
use deskd_testing::Desk;
use deskd_testing::bus::{Bus, Managed, Object};
use deskd_ui::dbus::path;
use deskd_ui::gdk::Key;
use deskd_ui::gio::{self, prelude::*};
use deskd_ui::glib::Variant;

const ADAPTER: &str = "/org/bluez/hci0";
const PHONE: &str = "/org/bluez/hci0/dev_1";
const MOUSE: &str = "/org/bluez/hci0/dev_2";
const EARS: &str = "/org/bluez/hci0/dev_3";

type Answer = Rc<RefCell<Option<Result<Variant, String>>>>;

/// Stands in for BlueZ.
struct Fake {
    bus: Bus,
    all: Managed,
    calls: Rc<RefCell<Vec<String>>>,
    /// The call to pair, which stays open during the questions.
    pairing: Rc<RefCell<Option<gio::DBusMethodInvocation>>>,
    has_agent: Rc<Cell<bool>>,
    /// A call to scan that isn't answered yet, if it is to wait.
    is_slow: Rc<Cell<bool>>,
    starting: Rc<RefCell<Option<gio::DBusMethodInvocation>>>,
}

impl Fake {
    fn new() -> Self {
        let bus = Bus::new();
        Self {
            all: bus.managed("/"),
            bus,
            calls: Rc::default(),
            pairing: Rc::default(),
            has_agent: Rc::default(),
            is_slow: Rc::default(),
            starting: Rc::default(),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.take()
    }

    fn start(&self) {
        let has_agent = self.has_agent.clone();
        let methods = "<method name='RegisterAgent'><arg type='o' direction='in'/>
                <arg type='s' direction='in'/></method>
            <method name='RequestDefaultAgent'><arg type='o' direction='in'/></method>
            <method name='UnregisterAgent'><arg type='o' direction='in'/></method>";
        let interface = "org.bluez.AgentManager1";
        self.bus
            .object("/org/bluez", interface, methods, move |name, _| {
                has_agent.set(name != "UnregisterAgent");
                Ok(None)
            });
        self.bus.own("org.bluez");
    }

    fn plug_in(&self) -> Rc<Object> {
        let (calls, all) = (self.calls.clone(), self.all.clone());
        let members = "<property name='Powered' type='b' access='readwrite'/>
            <property name='Discoverable' type='b' access='readwrite'/>
            <method name='StartDiscovery'/><method name='StopDiscovery'/>
            <method name='RemoveDevice'><arg type='o' direction='in'/></method>";
        let (is_slow, starting) = (self.is_slow.clone(), self.starting.clone());
        let answer = move |name: &str, arguments: &Variant, call: gio::DBusMethodInvocation| {
            calls.borrow_mut().push(name.to_owned());
            match name {
                "RemoveDevice" => all.remove(arguments.child_value(0).str().unwrap()),
                "StartDiscovery" if is_slow.get() => {
                    starting.replace(Some(call));
                    return;
                }
                "StopDiscovery" if starting.borrow().is_some() => {
                    call.return_dbus_error("org.bluez.Error.InProgress", "");
                    return;
                }
                _ => {}
            }
            call.return_value(None);
        };
        let interface = "org.bluez.Adapter1";
        let adapter = self.bus.object_with(ADAPTER, interface, members, answer);
        adapter.set("Powered", false);
        adapter.set("Discoverable", false);
        self.all.add(&adapter);
        adapter
    }

    fn device(&self, path: &str, name: &str, is_paired: bool) -> Rc<Object> {
        let (calls, pairing) = (self.calls.clone(), self.pairing.clone());
        let me: Rc<RefCell<Option<std::rc::Weak<Object>>>> = Rc::default();
        let this = me.clone();
        let members = "<property name='Trusted' type='b' access='readwrite'/>
            <property name='Alias' type='s' access='readwrite'/>
            <method name='Pair'/><method name='CancelPairing'/>
            <method name='Connect'/><method name='Disconnect'/>";
        let answer = move |name: &str, _: &Variant, call: gio::DBusMethodInvocation| {
            calls.borrow_mut().push(name.to_owned());
            let device = this.borrow().as_ref().unwrap().upgrade().unwrap();
            match name {
                "Pair" => {
                    pairing.replace(Some(call));
                    return;
                }
                "CancelPairing" => {
                    let pair = pairing.take().unwrap();
                    pair.return_dbus_error("org.bluez.Error.AuthenticationCanceled", "");
                }
                "Connect" if device.get("Refuses").is_some() => {
                    let error = "org.bluez.Error.Failed";
                    call.return_dbus_error(error, "br-connection-page-timeout");
                    return;
                }
                _ => device.set("Connected", name == "Connect"),
            }
            call.return_value(None);
        };
        let interface = "org.bluez.Device1";
        let device = self.bus.object_with(path, interface, members, answer);
        me.replace(Some(Rc::downgrade(&device)));
        device.set("Alias", if name.is_empty() { "AA-BB" } else { name });
        if !name.is_empty() {
            device.set("Name", name);
        }
        device.set("Paired", is_paired);
        device.set("Connected", false);
        device.set("Trusted", false);
        self.all.add(&device);
        device
    }

    /// Ask the agent something.
    fn ask(&self, method: &str, arguments: &[Variant]) -> Answer {
        ask_on(self.bus.connection(), method, arguments)
    }

    fn end_pairing(&self, device: &Object, error: Option<&str>) {
        let call = self.pairing.take().unwrap();
        match error {
            Some(error) => call.return_dbus_error(&format!("org.bluez.Error.{error}"), ""),
            None => {
                device.set("Paired", true);
                call.return_value(None);
            }
        }
    }
}

fn ask_on(bus: &gio::DBusConnection, method: &str, arguments: &[Variant]) -> Answer {
    let ours = gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>).unwrap();
    let answer = Answer::default();
    let result = answer.clone();
    bus.call(
        ours.unique_name().as_deref(),
        "/org/deskd/bluetooth",
        "org.bluez.Agent1",
        method,
        Some(&Variant::tuple_from_iter(arguments)),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        None::<&gio::Cancellable>,
        move |answer| {
            result.replace(Some(answer.map_err(|error| error.to_string())));
        },
    );
    answer
}

fn is_refused(answer: &Answer) -> bool {
    matches!(&*answer.borrow(), Some(Err(error)) if error.contains("Rejected"))
}

fn is_accepted(answer: &Answer) -> bool {
    matches!(&*answer.borrow(), Some(Ok(_)))
}

#[test]
#[ignore = "needs a display: scripts/test-headless.sh"]
fn bluetooth() {
    let fake = Fake::new();
    let desk = Desk::new();
    desk.add::<BluetoothMenu>();
    let nothing = Vec::<String>::new();

    // Before anything is there.
    desk.open("bluetooth");
    desk.wait("a reason", || desk.shows("Bluetooth service isn't running"));
    fake.start();
    desk.wait("the service", || desk.shows("No Bluetooth adapter found"));
    let adapter = fake.plug_in();
    let phone = fake.device(PHONE, "Phone", false);
    let mouse = fake.device(MOUSE, "mouse", true);
    let ears = fake.device(EARS, "Ears", true);
    ears.set("Connected", true);
    let battery = fake
        .bus
        .object(EARS, "org.bluez.Battery1", "", |_, _| Ok(None));
    battery.set("Percentage", 80_u8);
    fake.all.add(&battery);
    fake.device("/org/bluez/hci0/dev_4", "", false);
    desk.wait("the adapter", || !desk.shows("No Bluetooth adapter found"));
    assert!(desk.selected().starts_with("Bluetooth"));
    assert!(!desk.shows("Ears"), "it is off");

    // On.
    desk.enter();
    desk.wait("the devices", || desk.shows("Ears"));
    assert_eq!(adapter.get("Powered"), Some(true.to_variant()));
    assert!(desk.shows("80%") && !desk.shows("AA-BB"));
    let texts = desk.texts();
    let place = |name: &str| texts.iter().position(|text| text == name).unwrap();
    assert!(place("Ears") < place("mouse") && place("mouse") < place("Phone"));
    desk.go_to("Visible");
    desk.enter();
    desk.wait("the change", || {
        adapter.get("Discoverable") == Some(true.to_variant())
    });
    desk.check_sizes();
    desk.wait("the devices", || desk.shows("Phone"));

    // Scanning ends with the menu.
    desk.go_to("Scan for devices");
    desk.enter();
    assert!(desk.shows("Scanning…"));
    desk.wait("the scan", || !fake.calls.borrow().is_empty());
    desk.enter();
    desk.tap(Key::Escape);
    desk.wait("its end", || fake.calls.borrow().len() == 2);
    assert_eq!(fake.calls(), ["StartDiscovery", "StopDiscovery"]);
    desk.wait("the agent's end", || !fake.has_agent.get());

    // Even if BlueZ hasn't started it yet. It refuses to stop then.
    fake.is_slow.set(true);
    desk.open("bluetooth");
    desk.wait("the devices", || desk.shows("Phone"));
    desk.go_to("Scan for devices");
    desk.enter();
    desk.wait("the scan", || fake.starting.borrow().is_some());
    desk.tap(Key::Escape);
    desk.idle(Duration::from_millis(100));
    fake.calls();
    fake.is_slow.set(false);
    fake.starting.take().unwrap().return_value(None);
    desk.wait("its end", || !fake.calls.borrow().is_empty());
    assert_eq!(fake.calls(), ["StopDiscovery"]);
    desk.wait("the agent's end", || !fake.has_agent.get());

    let use_row = |device: &str, row: &str| {
        desk.wait("the device", || desk.shows(device));
        desk.go_to(device);
        desk.enter();
        desk.go_to(row);
        desk.enter();
    };
    desk.open("bluetooth");
    desk.wait("the agent", || fake.has_agent.get());

    // A device that asks by itself doesn't get the selection.
    desk.wait("the devices", || desk.shows("mouse"));
    let selected = desk.selected();
    let answer = fake.ask("RequestAuthorization", &[path(PHONE)]);
    desk.wait("the question", || desk.shows("Pair with Phone?"));
    assert_eq!(desk.selected(), selected);
    desk.idle(Duration::from_millis(1200));
    assert!(desk.shows("Pair with Phone?"), "it stays");
    desk.tap(Key::Escape);
    desk.wait("the refusal", || is_refused(&answer));
    assert_eq!(desk.host.current(), Some("bluetooth"));
    assert!(!desk.shows("Pair with Phone?"));
    assert_eq!(fake.calls(), nothing);

    // Only BlueZ may ask.
    let address = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap();
    let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
        | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
    let stranger =
        gio::DBusConnection::for_address_sync(&address, flags, None, None::<&gio::Cancellable>);
    let stranger = stranger.unwrap();
    let answer = ask_on(&stranger, "RequestAuthorization", &[path(PHONE)]);
    desk.wait("the refusal", || is_refused(&answer));
    assert!(!desk.shows("Pair with Phone?"));

    // Pairing, comparing a number.
    use_row("Phone", "Pair and connect");
    desk.wait("pairing", || fake.pairing.borrow().is_some());
    assert!(desk.shows("Pairing Phone…"));
    let answer = fake.ask("RequestAuthorization", &[path(PHONE)]);
    desk.wait("the answer", || is_accepted(&answer));
    let number = 4321_u32.to_variant();
    let answer = fake.ask("RequestConfirmation", &[path(PHONE), number.clone()]);
    desk.wait("the question", || desk.shows("Does Phone show 004321?"));
    assert_eq!(desk.selected(), "Yes");
    assert!(answer.borrow().is_none());
    desk.enter();
    desk.wait("the answer", || is_accepted(&answer));
    fake.end_pairing(&phone, None);
    desk.wait("the end", || desk.shows("Connected to Phone"));
    assert_eq!(phone.get("Trusted"), Some(true.to_variant()));
    assert_eq!(fake.calls(), ["Pair", "Connect"]);

    // Disconnect, rename, trust, and connecting in vain.
    use_row("Phone", "Disconnect");
    desk.wait("the end", || desk.shows("Disconnected Phone"));
    phone.set("Refuses", true);
    use_row("Phone", "Connect");
    desk.wait("the end", || {
        desk.shows("Couldn't connect to Phone: is it on and nearby?")
    });
    use_row("Phone", "Ask before it connects");
    desk.wait("the change", || {
        phone.get("Trusted") == Some(false.to_variant())
    });
    desk.wait("the new row", || desk.shows("Let it connect by itself"));
    desk.go_to("Rename");
    desk.enter();
    desk.fill_in(" Pocket ");
    desk.enter();
    desk.wait("the name", || desk.shows("Pocket"));
    assert_eq!(phone.get("Alias"), Some("Pocket".to_variant()));

    // Remove.
    use_row("mouse", "Remove");
    assert!(desk.shows("Remove mouse?"));
    fake.calls();
    desk.tap(Key::y);
    desk.wait("the end", || desk.shows("Removed mouse"));
    assert!(!desk.texts().contains(&"mouse".to_owned()));
    assert_eq!(fake.calls(), ["RemoveDevice"]);
    drop(mouse);

    // Codes to type here and there, and a wrong one.
    let mouse = fake.device(MOUSE, "Keys", false);
    use_row("Keys", "Pair and connect");
    desk.wait("pairing", || fake.pairing.borrow().is_some());
    let answer = fake.ask("RequestPasskey", &[path(MOUSE)]);
    desk.wait("the question", || desk.shows("Enter the code for Keys"));
    desk.fill_in("12x");
    desk.enter();
    assert!(desk.shows("The code has up to 6 digits"));
    desk.fill_in("007");
    desk.enter();
    desk.wait("the answer", || is_accepted(&answer));
    let code = answer.take().unwrap().unwrap();
    assert_eq!(code, (7_u32,).to_variant());
    let digits = |typed: u16| {
        let number = number.clone();
        fake.ask("DisplayPasskey", &[path(MOUSE), number, typed.to_variant()])
    };
    let answer = digits(0);
    desk.wait("the code", || desk.shows("Type 004321 on Keys"));
    desk.wait("the answer", || is_accepted(&answer));
    let answer = digits(1);
    desk.wait("the answer", || is_accepted(&answer));
    assert!(desk.shows("Type 004321 on Keys"));
    fake.end_pairing(&mouse, Some("AuthenticationFailed"));
    desk.wait("the end", || {
        desk.shows("Couldn't pair Keys: the code was wrong")
    });
    assert!(!desk.shows("Type 004321"));

    // Saying no cancels, and so does closing the device or the menu.
    for way in ["no", "device", "menu"] {
        fake.calls();
        use_row("Keys", "Pair and connect");
        desk.wait("pairing", || fake.pairing.borrow().is_some());
        let answer = fake.ask("RequestConfirmation", &[path(MOUSE), number.clone()]);
        desk.wait("the question", || desk.shows("Does Keys show"));
        match way {
            "menu" => desk.host.close(),
            "device" => {
                desk.go_to("Keys");
                desk.enter();
            }
            _ => {
                desk.go_to("No");
                desk.enter();
            }
        }
        desk.wait("the refusal", || is_refused(&answer));
        let text = "Canceled pairing Keys";
        desk.wait("the end", || {
            desk.shows(text) || desk.notes().iter().any(|note| note.contains(text))
        });
        assert_eq!(fake.calls(), ["Pair", "CancelPairing"]);
    }
    desk.wait("the agent's end", || !fake.has_agent.get());
}
