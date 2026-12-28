//! BlueZ: what it knows, and what it can be asked to do.

use deskd_core::text::clean;
use deskd_ui::dbus::{self, Objects, Service, path};
use deskd_ui::glib::variant::{ToVariant, Variant};
use deskd_ui::{gio, glib};

pub const SERVICE: Service = Service {
    name: "org.bluez",
    manager: "/",
};
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";

const PAIR_TIME: i32 = 60_000;
const CONNECT_TIME: i32 = 30_000;

type Done = Result<(), glib::Error>;

#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub path: String,
    pub is_on: bool,
    pub is_visible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub path: String,
    pub name: String,
    /// Scans find many devices that only show an address.
    pub has_name: bool,
    pub is_paired: bool,
    pub is_connected: bool,
    /// Whether it may connect without a question.
    pub is_trusted: bool,
    /// In percent.
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub is_running: bool,
    pub adapter: Option<Adapter>,
    pub devices: Vec<Device>,
}

impl State {
    pub async fn read() -> Self {
        match SERVICE.objects().await {
            Ok(objects) => Self::of(&objects),
            Err(_) => Self::default(),
        }
    }

    fn of(objects: &Objects) -> Self {
        let adapter = objects.paths(ADAPTER).into_iter().next();
        let adapter = adapter.map(|path| {
            let is = |name| objects.get(&path, ADAPTER, name) == Some(true);
            Adapter {
                is_on: is("Powered"),
                is_visible: is("Discoverable"),
                path,
            }
        });
        let devices = objects.paths(DEVICE).into_iter().map(|path| {
            let is = |name| objects.get(&path, DEVICE, name) == Some(true);
            let alias: Option<String> = objects.get(&path, DEVICE, "Alias");
            Device {
                name: name(&alias.unwrap_or_default()),
                has_name: objects.get::<String>(&path, DEVICE, "Name").is_some(),
                is_paired: is("Paired"),
                is_connected: is("Connected"),
                is_trusted: is("Trusted"),
                battery: objects.get(&path, BATTERY, "Percentage"),
                path,
            }
        });
        Self {
            is_running: true,
            adapter,
            devices: devices.collect(),
        }
    }

    pub fn device(&self, path: &str) -> Option<&Device> {
        self.devices.iter().find(|device| device.path == path)
    }

    pub fn name(&self, path: &str) -> String {
        let device = self.device(path);
        device.map_or_else(|| name(""), |device| device.name.clone())
    }
}

/// A name chosen by others, on one line.
fn name(alias: &str) -> String {
    let name = clean(alias);
    if name.is_empty() {
        "Unknown device".into()
    } else {
        name
    }
}

impl Adapter {
    async fn call(&self, method: &str, arguments: Option<&Variant>) -> Done {
        let answer = SERVICE.call(&self.path, ADAPTER, method, arguments, -1);
        answer.await.map(|_| ())
    }

    pub async fn turn(&self, on: bool) -> Done {
        SERVICE
            .set(&self.path, ADAPTER, "Powered", &on.to_variant())
            .await
    }

    pub async fn show(&self, on: bool) -> Done {
        SERVICE
            .set(&self.path, ADAPTER, "Discoverable", &on.to_variant())
            .await
    }

    /// BlueZ goes on until `stop_scan`.
    pub async fn scan(&self) -> Done {
        self.call("StartDiscovery", None).await
    }

    pub async fn stop_scan(&self) -> Done {
        self.call("StopDiscovery", None).await
    }

    pub async fn remove(&self, device: &str) -> Done {
        let arguments = Variant::tuple_from_iter([path(device)]);
        self.call("RemoveDevice", Some(&arguments)).await
    }
}

async fn call(device: &str, method: &str, timeout: i32) -> Done {
    let answer = SERVICE.call(device, DEVICE, method, None, timeout);
    answer.await.map(|_| ())
}

pub async fn pair(device: &str) -> Done {
    call(device, "Pair", PAIR_TIME).await
}

pub async fn cancel_pairing(device: &str) -> Done {
    call(device, "CancelPairing", -1).await
}

pub async fn connect(device: &str) -> Done {
    call(device, "Connect", CONNECT_TIME).await
}

pub async fn disconnect(device: &str) -> Done {
    call(device, "Disconnect", CONNECT_TIME).await
}

pub async fn trust(device: &str, on: bool) -> Done {
    SERVICE
        .set(device, DEVICE, "Trusted", &on.to_variant())
        .await
}

pub async fn rename(device: &str, name: &str) -> Done {
    SERVICE
        .set(device, DEVICE, "Alias", &name.to_variant())
        .await
}

/// Explain an error of BlueZ in a few words.
pub fn reason(error: &glib::Error) -> String {
    let name = gio::DBusError::remote_error(error).unwrap_or_default();
    let known = match name.rsplit('.').next().unwrap_or_default() {
        "AuthenticationFailed" => "the code was wrong",
        "AuthenticationRejected" => "it refused",
        "AuthenticationCanceled" => "canceled",
        "AuthenticationTimeout" => "it took too long",
        "ConnectionAttemptFailed" => "is it on and nearby?",
        "InProgress" => "it is already busy",
        "NotReady" => "Bluetooth is off",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let text = error.message().to_lowercase();
    if error.matches(gio::IOErrorEnum::TimedOut)
        || text.contains("timeout")
        || text.contains("host is down")
    {
        return "is it on and nearby?".into();
    }
    let text = dbus::reason(error);
    if text.is_empty() {
        "unknown error".into()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors() {
        for (name, text, expected) in [
            ("AuthenticationFailed", "", "the code was wrong"),
            (
                "Failed",
                "br-connection-page-timeout",
                "is it on and nearby?",
            ),
            ("Failed", "Host is down", "is it on and nearby?"),
            ("Failed", "something\nelse", "something else"),
            ("Failed", "", "unknown error"),
        ] {
            let name = format!("org.bluez.Error.{name}");
            let error = gio::DBusError::new_for_dbus_error(&name, text);
            assert_eq!(reason(&error), expected, "{name} {text}");
        }
        let error = glib::Error::new(gio::IOErrorEnum::TimedOut, "Too slow");
        assert_eq!(reason(&error), "is it on and nearby?");
    }
}
