//! Notices changes to the settings files.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use crate::Host;

/// How long the files must be left alone first, as editors save in several steps.
const QUIET: Duration = Duration::from_millis(100);

/// Reload the settings whenever one of their files changes, for as long as the
/// returned monitor is kept. It watches the folder, as editors replace files.
pub fn watch(host: &Rc<Host>) -> io::Result<gio::FileMonitor> {
    let folder = host.settings_folder();
    fs::create_dir_all(folder)?;
    let monitor = gio::File::for_path(folder)
        .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .map_err(io::Error::other)?;
    // GIO would otherwise pass on changes to a file being written only now and then.
    monitor.set_rate_limit(0);
    let host = Rc::downgrade(host);
    let waiting: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    monitor.connect_changed(move |_, file, other, _| {
        let is_settings = |file: &gio::File| {
            file.path()
                .is_some_and(|path| path.extension().is_some_and(|end| end == "toml"))
        };
        if !is_settings(file) && !other.is_some_and(is_settings) {
            return;
        }
        if let Some(timer) = waiting.take() {
            timer.remove();
        }
        let (host, done) = (host.clone(), waiting.clone());
        waiting.replace(Some(glib::timeout_add_local_once(QUIET, move || {
            done.take(); // it has run, so it can't be removed any more
            if let Some(host) = host.upgrade() {
                host.reload_all();
            }
        })));
    });
    Ok(monitor)
}
