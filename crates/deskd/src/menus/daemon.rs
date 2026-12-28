//! Keeps every menu ready, so that they open at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};
use deskd_core::hypr::Hypr;
use deskd_core::ipc;
use deskd_core::logs;
use deskd_core::paths::Paths;
use deskd_ui::gio::{self, prelude::*};
use deskd_ui::glib;
use deskd_ui::menu::Context;
use deskd_ui::{Host, gtk4, reload};

use crate::registry;

/// Held on the session bus, so that only one daemon runs.
const ID: &str = "org.jakestarr.deskd";

/// How often to look for old logs. Time asleep doesn't count, so this is short.
const CLEANUP: Duration = Duration::from_secs(60 * 60);

thread_local! {
    /// Set on the main thread, the only one that may use GTK.
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}

pub fn run(paths: Paths) -> Result<()> {
    let app = gtk4::Application::builder().application_id(ID).build();
    // What has to live as long as the daemon.
    let kept = RefCell::new(None);
    app.connect_startup(move |app| {
        let bus = app.dbus_connection();
        let context = Context::new(paths.clone(), Hypr::from_env(), move |title, text| {
            notify(bus.as_ref(), title, text)
        });
        // What came with an update, or was never imported.
        if let Err(error) = registry::import(&paths) {
            context.notify("Old settings not imported", &format!("{error:#}"));
        }
        let host = Host::new(context.clone());
        registry::register(&host, &context);
        if let Some(hypr) = Hypr::from_env() {
            thread::spawn(move || deskd_bar::run(&hypr));
        }
        let watched = paths.clone();
        thread::spawn(move || deskd_power::warn::watch(&watched));
        let paths = paths.clone();
        thread::spawn(move || {
            loop {
                logs::remove_old(&paths);
                thread::sleep(CLEANUP);
            }
        });
        let watch = reload::watch(&host).inspect_err(|error| {
            context.notify("Settings won't reload by themselves", &error.to_string());
        });
        host.reload_all(); // reports mistakes, also ones from before the start

        HOST.set(Some(host));
        let listening = ipc::socket().map(|socket| ipc::listen(&socket, answer));
        if !matches!(listening, Some(Ok(()))) {
            eprintln!("the deskd command won't work: can't listen in XDG_RUNTIME_DIR");
        }
        kept.replace(Some((app.hold(), watch)));
    });
    app.connect_activate(|_| {}); // sent by a second daemon, which then ends
    let code = app.run_with_args::<&str>(&[]);
    if code != glib::ExitCode::SUCCESS {
        bail!("the daemon ended with an error");
    }
    Ok(())
}

/// Pass a request to the main thread and wait for the answer.
fn answer(request: String) -> String {
    let (sender, receiver) = mpsc::channel();
    glib::MainContext::default().invoke(move || {
        let host = HOST.with_borrow(Clone::clone);
        // Nobody waits any more if this fails.
        let _ = sender.send(host.map_or_else(String::new, |host| handle(&host, &request)));
    });
    receiver
        .recv()
        .unwrap_or_else(|_| "deskd is stopping".to_owned())
}

/// Do what a request asks. Returns what went wrong, or nothing.
fn handle(host: &Rc<Host>, request: &str) -> String {
    let words: Vec<&str> = request.split_whitespace().collect();
    let (menu, found) = match words[..] {
        ["toggle", menu] => (menu, host.toggle(menu)),
        ["open", menu] => (menu, host.open(menu)),
        ["open", menu, row] => (menu, host.open_at(menu, row)),
        _ => return format!("deskd doesn't know \"{request}\"; was it restarted after an update?"),
    };
    if found {
        return String::new();
    }
    format!(
        "there is no menu \"{menu}\"; the menus are: {}",
        host.names().join(", ")
    )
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
