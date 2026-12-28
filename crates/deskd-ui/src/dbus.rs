//! Services on the system bus that list their objects, such as NetworkManager.

use std::collections::HashMap;

use deskd_core::text::clean;
use gtk4::glib::variant::{FromVariant, ToVariant, Variant};
use gtk4::{gio, glib};

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

type Interfaces = HashMap<String, HashMap<String, Variant>>;

/// What a service had to say about its objects at one moment.
#[derive(Clone, Debug, Default)]
pub struct Objects(HashMap<String, Interfaces>);

impl Objects {
    pub fn get<T: FromVariant>(&self, path: &str, interface: &str, name: &str) -> Option<T> {
        self.0.get(path)?.get(interface)?.get(name)?.get()
    }

    pub fn has(&self, path: &str, interface: &str) -> bool {
        self.0
            .get(path)
            .is_some_and(|all| all.contains_key(interface))
    }

    /// The objects with an interface.
    pub fn paths(&self, interface: &str) -> Vec<String> {
        let all = self.0.iter();
        let found = all.filter(|(_, interfaces)| interfaces.contains_key(interface));
        let mut paths: Vec<String> = found.map(|(path, _)| path.clone()).collect();
        paths.sort_unstable();
        paths
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Service {
    pub name: &'static str,
    /// The object that lists the others.
    pub manager: &'static str,
}

impl Service {
    /// Everything at once. Fails if the service isn't running, and doesn't start it.
    pub async fn objects(&self) -> Result<Objects, glib::Error> {
        let interface = "org.freedesktop.DBus.ObjectManager";
        let answer = self
            .call(self.manager, interface, "GetManagedObjects", None, -1)
            .await?;
        let mut objects = HashMap::new();
        for object in answer.child_value(0).iter() {
            // A path isn't a string to glib, though it holds one.
            let path = object.child_value(0).str().unwrap_or_default().to_owned();
            let interfaces = object.child_value(1).get::<Interfaces>();
            objects.insert(path, interfaces.unwrap_or_default());
        }
        Ok(Objects(objects))
    }

    /// `timeout` is in milliseconds, or -1 for the usual one.
    pub async fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        arguments: Option<&Variant>,
        timeout: i32,
    ) -> Result<Variant, glib::Error> {
        let bus = gio::bus_get_future(gio::BusType::System).await?;
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        bus.call_future(
            Some(self.name),
            path,
            interface,
            method,
            arguments,
            None,
            flags,
            timeout,
        )
        .await
    }

    /// The connection that has the service's name now.
    pub async fn owner(&self) -> Option<String> {
        let bus = gio::bus_get_future(gio::BusType::System).await.ok()?;
        let name = "org.freedesktop.DBus";
        let arguments = (self.name,).to_variant();
        let answer = bus.call_future(
            Some(name),
            "/org/freedesktop/DBus",
            name,
            "GetNameOwner",
            Some(&arguments),
            None,
            gio::DBusCallFlags::NONE,
            -1,
        );
        answer.await.ok()?.child_value(0).get()
    }

    pub async fn set(
        &self,
        path: &str,
        interface: &str,
        name: &str,
        value: &Variant,
    ) -> Result<(), glib::Error> {
        let arguments = (interface, name, value).to_variant();
        self.call(path, PROPERTIES, "Set", Some(&arguments), -1)
            .await
            .map(|_| ())
    }
}

/// A path as D-Bus wants it.
pub fn path(path: &str) -> Variant {
    glib::variant::ObjectPath::try_from(path.to_owned())
        .map_or_else(|_| no_path(), |path| path.to_variant())
}

/// Stands for nothing.
pub fn no_path() -> Variant {
    let path = glib::variant::ObjectPath::try_from("/".to_owned());
    path.expect("a valid path").to_variant()
}

/// An error's text, without the names in front.
pub fn reason(error: &glib::Error) -> String {
    let text = error.message();
    clean(text.rsplit(": ").next().unwrap_or(text))
}
