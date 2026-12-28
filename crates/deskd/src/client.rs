//! Asks the running daemon for something over D-Bus.

use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use deskd_ui::gio::{self, prelude::*};
use deskd_ui::glib::{self, prelude::*};

use crate::{daemon, registry};

const SERVICE: &str = "deskd.service";
/// How long the daemon may take to start.
const PATIENCE: Duration = Duration::from_secs(3);
/// The Python popups, until their menus have moved here.
const PYTHON: (&str, &str) = ("org.jakestarr.barpopups", "/org/jakestarr/barpopups");

/// Use one of the daemon's actions on a menu. Starts the daemon if necessary.
pub fn ask(action: &str, menu: &str) -> Result<()> {
    let known = registry::names();
    if !known.contains(&menu) {
        bail!(
            "there is no menu \"{menu}\"; the menus are: {}",
            known.join(", ")
        );
    }
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .context("can't reach the session bus")?;
    let send = || {
        bus.call_sync(
            Some(daemon::ID),
            daemon::OBJECT,
            "org.gtk.Actions",
            "Activate",
            Some(&activate(action, menu)),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            2000,
            gio::Cancellable::NONE,
        )
    };
    let Err(error) = send() else { return Ok(()) };
    if !is_missing(&error) {
        return Err(error).context("deskd didn't answer");
    }
    let started = Command::new("systemctl")
        .args(["--user", "start", SERVICE])
        .status();
    if !started.is_ok_and(|status| status.success()) {
        bail!("deskd isn't running, and {SERVICE} didn't start");
    }
    let start = Instant::now();
    loop {
        match send() {
            Ok(_) => return Ok(()),
            Err(error) if !is_missing(&error) || start.elapsed() > PATIENCE => {
                return Err(error).context("deskd started but didn't answer");
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn is_missing(error: &glib::Error) -> bool {
    matches!(
        error.kind::<gio::DBusError>(),
        Some(gio::DBusError::ServiceUnknown | gio::DBusError::NameHasNoOwner)
    )
}

/// The arguments of org.gtk.Actions.Activate.
fn activate(action: &str, menu: &str) -> glib::Variant {
    let platform = glib::VariantDict::new(None).end();
    glib::Variant::tuple_from_iter([
        action.to_variant(),
        glib::Variant::array_from_iter::<glib::Variant>([menu.to_variant().to_variant()]),
        platform,
    ])
}

/// Open one of the Python popups, without waiting for it.
pub fn open_python(bus: &gio::DBusConnection, menu: &str) {
    bus.call(
        Some(PYTHON.0),
        PYTHON.1,
        "org.gtk.Actions",
        "Activate",
        Some(&activate("open", menu)),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        2000,
        gio::Cancellable::NONE,
        |result| {
            if let Err(error) = result {
                eprintln!("the settings menu didn't open: {error}");
            }
        },
    );
}
