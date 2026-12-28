//! Keeps every menu ready, so that they open at once.

use std::cell::RefCell;
use std::collections::HashMap;

use anyhow::{Result, bail};
use deskd_core::hypr::Hypr;
use deskd_core::paths::Paths;
use deskd_ui::gio::{self, prelude::*};
use deskd_ui::glib::{self, prelude::*};
use deskd_ui::menu::Context;
use deskd_ui::{Host, gtk4, reload};

use crate::{client, registry};

pub const ID: &str = "org.jakestarr.deskd";
pub const OBJECT: &str = "/org/jakestarr/deskd";

pub fn run(paths: Paths) -> Result<()> {
    let app = gtk4::Application::builder().application_id(ID).build();
    // What has to live as long as the daemon.
    let kept = RefCell::new(None);
    app.connect_startup(move |app| {
        let bus = app.dbus_connection();
        let (notifier, home) = (bus.clone(), bus);
        let context = Context::new(
            paths.clone(),
            Hypr::from_env(),
            move |title, text| notify(notifier.as_ref(), title, text),
            move || {
                // Settings is still a Python popup.
                if let Some(bus) = &home {
                    client::open_python(bus, "settings");
                }
            },
        );
        let host = Host::new(context.clone());
        registry::register(&host);
        let watch = reload::watch(&host).inspect_err(|error| {
            context.notify("Settings won't reload by themselves", &error.to_string());
        });
        host.reload_all(); // reports mistakes, also ones from before the start

        for (name, use_it) in [
            ("toggle", Host::toggle as fn(&_, &str) -> bool),
            ("open", Host::open),
        ] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let host = host.clone();
            action.connect_activate(move |_, menu| {
                if let Some(menu) = menu.and_then(|menu| menu.str()) {
                    use_it(&host, menu);
                }
            });
            app.add_action(&action);
        }
        kept.replace(Some((app.hold(), host, watch)));
    });
    app.connect_activate(|_| {}); // sent by a second daemon, which then ends
    let code = app.run_with_args::<&str>(&[]);
    if code != glib::ExitCode::SUCCESS {
        bail!("the daemon ended with an error");
    }
    Ok(())
}

fn notify(bus: Option<&gio::DBusConnection>, title: &str, text: &str) {
    eprintln!("{title}: {text}");
    let Some(bus) = bus else { return };
    // The text can quote a file, and "<" would start markup.
    let text = glib::markup_escape_text(text);
    let nothing: [&str; 0] = [];
    let hints: HashMap<String, glib::Variant> = HashMap::new();
    let arguments = (
        "deskd",
        0u32,
        "",
        title,
        text.as_str(),
        &nothing[..],
        hints,
        -1i32,
    );
    bus.call(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "Notify",
        Some(&arguments.to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        |result| {
            if let Err(error) = result {
                eprintln!("notification not shown: {error}");
            }
        },
    );
}
