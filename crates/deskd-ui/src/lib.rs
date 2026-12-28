//! The menus' window, rows, keys and styles.

pub mod dbus;
pub mod host;
pub mod items;
pub mod jobs;
pub mod keys;
pub mod list;
pub mod menu;
pub mod reload;
pub mod rows;
mod style;
mod window;

pub use deskd_core::{edge, look};
pub use gtk4::{self, gdk, gio, glib};
pub use host::Host;
