//! A message bus of its own, with stand-in services.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use deskd_ui::gio::{self, prelude::*};
use deskd_ui::glib::{self, Variant};

const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><policy context="default">
<allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#;

/// Takes the place of the system bus.
pub struct Bus {
    _folder: tempfile::TempDir,
    launcher: Child,
    connection: gio::DBusConnection,
}

impl Bus {
    /// Must come before `Desk::new`.
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (socket, config) = (folder.path().join("bus"), folder.path().join("bus.conf"));
        fs::write(&config, CONFIG).unwrap();
        // The launcher wants to know the user's service manager, but starts nothing with it.
        let runtime = format!(
            "XDG_RUNTIME_DIR=/run/user/{}",
            rustix::process::getuid().as_raw()
        );
        let launcher = Command::new("systemd-socket-activate")
            .args(["-E", &runtime, "-l"])
            .arg(&socket)
            .args(["dbus-broker-launch", "--scope", "user", "--config-file"])
            .arg(&config)
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while !socket.exists() {
            assert!(start.elapsed() < Duration::from_secs(5), "no message bus");
            thread::sleep(Duration::from_millis(5));
        }
        let address = format!("unix:path={}", socket.display());
        // SAFETY: nothing else runs yet that could read the environment.
        unsafe { env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &address) };
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let connection =
            gio::DBusConnection::for_address_sync(&address, flags, None, None::<&gio::Cancellable>);
        Self {
            _folder: folder,
            launcher,
            connection: connection.expect("a message bus"),
        }
    }

    /// The connection that the services are on.
    pub fn connection(&self) -> &gio::DBusConnection {
        &self.connection
    }

    /// Have a service with this name.
    pub fn own(&self, name: &str) -> gio::OwnerId {
        let flags = gio::BusNameOwnerFlags::NONE;
        gio::bus_own_name_on_connection(&self.connection, name, flags, |_, _| {}, |_, _| {})
    }

    /// Add an object with one interface. `answer` gets each call's name and arguments, and
    /// returns what to answer, or an error's name and text.
    pub fn object(
        &self,
        path: &str,
        interface: &str,
        members: &str,
        answer: impl Fn(&str, &Variant) -> Result<Option<Variant>, (String, String)> + 'static,
    ) -> Rc<Object> {
        self.object_with(
            path,
            interface,
            members,
            move |method, arguments, call| match answer(method, arguments) {
                Ok(value) => call.return_value(value.as_ref()),
                Err((name, text)) => call.return_dbus_error(&name, &text),
            },
        )
    }

    /// The same, but `answer` gets the call, which it can answer later.
    pub fn object_with(
        &self,
        path: &str,
        interface: &str,
        members: &str,
        answer: impl Fn(&str, &Variant, gio::DBusMethodInvocation) + 'static,
    ) -> Rc<Object> {
        let xml = format!("<node><interface name='{interface}'>{members}</interface></node>");
        let info = gio::DBusNodeInfo::for_xml(&xml).unwrap();
        let info = info.lookup_interface(interface).unwrap();
        let object = Rc::new(Object {
            connection: self.connection.clone(),
            path: path.to_owned(),
            interface: interface.to_owned(),
            properties: RefCell::default(),
            id: RefCell::default(),
        });
        let (get, set) = (object.clone(), object.clone());
        let id = self
            .connection
            .register_object(path, &info)
            .method_call(move |_, _, _, _, method, arguments, call| {
                answer(method, &arguments, call);
            })
            .property(move |_, _, _, _, name| {
                let properties = get.properties.borrow();
                let value = properties.get(name);
                value
                    .unwrap_or_else(|| panic!("{}.{name} is not set", get.interface))
                    .clone()
            })
            .set_property(move |_, _, _, _, name, value| {
                set.set(name, value);
                true
            })
            .build()
            .unwrap();
        object.id.replace(Some(id));
        object
    }
}

/// Lists objects, as services with many of them do.
#[derive(Clone, Default)]
pub struct Managed(Rc<RefCell<Vec<Rc<Object>>>>);

impl Managed {
    pub fn add(&self, object: &Rc<Object>) {
        self.0.borrow_mut().push(object.clone());
    }

    /// Take away everything at a path.
    pub fn remove(&self, path: &str) {
        self.0.borrow_mut().retain(|object| {
            if object.path == path {
                object.remove();
            }
            object.path != path
        });
    }

    fn answer(&self) -> Variant {
        let mut all: BTreeMap<glib::variant::ObjectPath, HashMap<String, Properties>> =
            BTreeMap::new();
        for object in &*self.0.borrow() {
            let path = object.path.clone().try_into().unwrap();
            let properties = object.properties.borrow().clone().into_iter().collect();
            let interfaces = all.entry(path).or_default();
            interfaces.insert(object.interface.clone(), properties);
        }
        Variant::tuple_from_iter([all.to_variant()])
    }
}

type Properties = HashMap<String, Variant>;

impl Bus {
    /// Add an object at `path` that lists others.
    pub fn managed(&self, path: &str) -> Managed {
        let managed = Managed::default();
        let list = managed.clone();
        self.object(
            path,
            "org.freedesktop.DBus.ObjectManager",
            "<method name='GetManagedObjects'><arg type='a{oa{sa{sv}}}' direction='out'/></method>",
            move |_, _| Ok(Some(list.answer())),
        );
        managed
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.launcher.kill();
        let _ = self.launcher.wait();
    }
}

pub struct Object {
    connection: gio::DBusConnection,
    path: String,
    interface: String,
    properties: RefCell<BTreeMap<String, Variant>>,
    id: RefCell<Option<gio::RegistrationId>>,
}

impl Object {
    pub fn get(&self, name: &str) -> Option<Variant> {
        self.properties.borrow().get(name).cloned()
    }

    /// Change a property and tell everyone.
    pub fn set(&self, name: &str, value: impl ToVariant) {
        let value = value.to_variant();
        let value = value.as_variant().unwrap_or(value); // out of the box that calls put it in
        let changed = glib::VariantDict::new(None);
        changed.insert_value(name, &value);
        self.properties.borrow_mut().insert(name.to_owned(), value);
        let nothing: [&str; 0] = [];
        self.emit_as(
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &Variant::tuple_from_iter([
                self.interface.to_variant(),
                changed.end(),
                nothing[..].to_variant(),
            ]),
        );
    }

    pub fn emit(&self, signal: &str, arguments: &Variant) {
        self.emit_as(&self.interface, signal, arguments);
    }

    fn emit_as(&self, interface: &str, signal: &str, arguments: &Variant) {
        self.connection
            .emit_signal(None, &self.path, interface, signal, Some(arguments))
            .unwrap();
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn remove(&self) {
        if let Some(id) = self.id.take() {
            self.connection.unregister_object(id).unwrap();
        }
    }
}
