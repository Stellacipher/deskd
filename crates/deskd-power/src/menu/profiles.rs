//! The power profiles service. tuned-ppd remembers a choice made here after a restart,
//! which tuned-adm wouldn't.

use std::cell::RefCell;
use std::rc::Rc;

use deskd_core::text::clean;
use deskd_ui::gio::{self, prelude::*};
use deskd_ui::glib;

const NAME: &str = "net.hadess.PowerProfiles";
const PATH: &str = "/net/hadess/PowerProfiles";
const PROPERTY: &str = "ActiveProfile";

/// Keeps up with the service, also if that starts or stops.
#[derive(Clone, Default)]
pub struct Profiles(Rc<RefCell<Option<gio::DBusProxy>>>);

impl Profiles {
    pub fn follow(changed: impl Fn() + 'static) -> Self {
        let this = Self::default();
        let service = this.0.clone();
        glib::spawn_future_local(async move {
            let proxy = gio::DBusProxy::for_bus_future(
                gio::BusType::System,
                gio::DBusProxyFlags::DO_NOT_AUTO_START,
                None,
                NAME,
                PATH,
                NAME,
            );
            match proxy.await {
                Ok(proxy) => {
                    service.replace(Some(proxy));
                    changed();
                }
                Err(error) => eprintln!("no power profiles: {error}"),
            }
        });
        this
    }

    /// None: the service isn't there.
    pub fn active(&self) -> Option<String> {
        let service = self.0.borrow();
        service.as_ref()?.cached_property(PROPERTY)?.get()
    }

    /// Switch to a profile. `done` gets the reason if that failed.
    pub fn choose(&self, profile: &str, done: impl FnOnce(Result<(), String>) + 'static) {
        let Some(service) = self.0.borrow().clone() else {
            return;
        };
        let value = (NAME, PROPERTY, profile.to_variant()).to_variant();
        glib::spawn_future_local(async move {
            let set = service.connection().call_future(
                Some(NAME),
                PATH,
                "org.freedesktop.DBus.Properties",
                "Set",
                Some(&value),
                None,
                gio::DBusCallFlags::NONE,
                -1,
            );
            done(set.await.map(|_| ()).map_err(|error| reason(&error)));
        });
    }
}

/// An error's text, without the names in front.
fn reason(error: &glib::Error) -> String {
    let text = error.message();
    clean(text.rsplit(": ").next().unwrap_or(text))
}

/// Ask whether this computer can hibernate. It can't without swap space, for example.
pub fn can_hibernate(answer: impl FnOnce(bool) + 'static) {
    glib::spawn_future_local(async move {
        let Ok(bus) = gio::bus_get_future(gio::BusType::System).await else {
            return;
        };
        let can = bus.call_future(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "CanHibernate",
            None,
            None,
            gio::DBusCallFlags::NONE,
            -1,
        );
        let can = can.await.ok().and_then(|can| can.get::<(String,)>());
        if let Some((can,)) = can {
            answer(can != "na");
        }
    });
}
